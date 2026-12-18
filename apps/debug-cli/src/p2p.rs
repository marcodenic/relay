use super::{Cli, normalize_room_name, show, stdin_lines};
use anyhow::{Context, Result};
use relay_app_services::{AppConfig, AppRuntime, start};
use relay_core_model::{EventKind, NetworkStatus, SendOutcome};
use serde_json::json;
use std::{process::ExitCode, time::Duration};
use tokio::time::{Instant, sleep_until};
use tracing_subscriber::EnvFilter;

pub(super) async fn run(cli: Cli, opts: super::Peer) -> Result<ExitCode> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .with_target(false)
        .without_time()
        .init();

    let mut peer = start(AppConfig {
        nickname: cli.nickname.unwrap_or_else(|| "guest".into()),
        listen_port: opts.port.unwrap_or_default(),
        room_topic: normalize_room_name(cli.room.as_deref().unwrap_or("#global")),
        data_dir: opts.data_dir,
        dial_addresses: opts.dial,
        rendezvous_addresses: opts.rendezvous,
        rendezvous_namespace: opts.rendezvous_namespace,
        relay_addresses: opts.relay,
    })
    .await?;
    let json = cli.json;
    let interactive = !cli.no_stdin && cli.send.is_none();
    let key: String = peer.pubkey.iter().map(|b| format!("{b:02x}")).collect();
    show(
        json,
        &json!({
            "type":"startup","peer_id":peer.local_peer_id,"pubkey":key,"room_id":peer.active_room,
            "non_interactive":!interactive,"send_mode":cli.send.is_some()
        }),
        format!(
            "Peer {} · {} · /help for commands",
            peer.local_peer_id, peer.active_room
        ),
    );
    status(json, &peer.status_rx.borrow());
    for event in peer
        .recent_events
        .iter()
        .filter(|e| e.kind == EventKind::Message)
    {
        let nickname = event.display_name();
        let body = String::from_utf8_lossy(&event.body);
        show(
            json,
            &json!({"type":"message","source":"replay","room_id":event.room_id,
             "nickname":nickname,"content":body}),
            format!("[history] <{nickname}> {body}"),
        );
    }

    if let Some(text) = cli.send {
        return tokio::select! {
            result=send_once(&mut peer,text,opts.send_timeout_secs,json)=>result,
            _=tokio::signal::ctrl_c()=>Ok(ExitCode::FAILURE),
        };
    }
    let mut lines = stdin_lines(interactive);
    loop {
        tokio::select! {
            result=update(&mut peer,json)=>result?,
            line=lines.recv(), if interactive=>{
                let Some(line)=line else {break};
                if line.trim()=="/quit"{break;}
                if line.starts_with('/') {
                    command(&mut peer,line.trim(),json).await;
                }else if !line.is_empty(){
                    peer.queue_message(line).await?;
                }
            }
            _=tokio::signal::ctrl_c()=>{
                show(json,&json!({"type":"shutdown","reason":"signal"}),"Disconnected");
                break;
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn status(json: bool, s: &NetworkStatus) {
    show(
        json,
        &json!({"type":"status","status":s}),
        format!(
            "status> mode={} relay={} peers={}",
            s.connection_mode, s.relay_enabled, s.connected_peers
        ),
    );
}

async fn update(peer: &mut AppRuntime, json: bool) -> Result<()> {
    tokio::select! {
        changed=peer.status_rx.changed()=>{
            changed.context("status channel closed")?;
            status(json,&peer.status_rx.borrow());
        }
        log=peer.log_rx.recv()=>{
            let event=log.context("log channel closed")?;
            show(json,&json!({"type":"log","event":event}),format!("info> {event}"));
        }
        incoming=peer.message_rx.recv()=>{
            let msg=incoming.context("message channel closed")?;
            show(json,&json!({"type":"message","source":"live","message":msg}),
                format!("[{}] <{}> {}",msg.room_id,msg.nickname,msg.content));
        }
    }
    Ok(())
}

async fn pump(
    peer: &mut AppRuntime,
    json: bool,
    end: Instant,
    waiting_for_peer: bool,
) -> Result<()> {
    while !waiting_for_peer || peer.status_rx.borrow().connected_peers == 0 {
        tokio::select! {
            _=sleep_until(end)=>break,
            result=update(peer,json)=>result?,
        }
    }
    Ok(())
}

async fn send_once(
    peer: &mut AppRuntime,
    text: String,
    seconds: u64,
    json: bool,
) -> Result<ExitCode> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    pump(peer, json, deadline, true).await?;
    let result = if peer.status_rx.borrow().connected_peers == 0 {
        SendOutcome::Failed {
            room_id: peer.active_room.clone(),
            reason: format!("timed out waiting for a connected peer after {seconds}s"),
        }
    } else {
        // Let the GossipSub mesh form and flush the publication before exiting.
        pump(
            peer,
            json,
            deadline.min(Instant::now() + Duration::from_secs(3)),
            false,
        )
        .await?;
        peer.send_message(text).await?
    };
    let (code, text) = match &result {
        SendOutcome::Published {
            room_id,
            event_id,
            seq,
            lamport_ts,
        } => {
            pump(peer, json, Instant::now() + Duration::from_secs(1), false).await?;
            (
                ExitCode::SUCCESS,
                format!(
                    "send> published room={room_id} event={event_id} seq={seq} lamport={lamport_ts}"
                ),
            )
        }
        SendOutcome::Failed { room_id, reason } => (
            ExitCode::FAILURE,
            format!("send> failed room={room_id} reason={reason}"),
        ),
    };
    show(json, &json!({"type":"send_result","result":result}), text);
    Ok(code)
}

async fn command(peer: &mut AppRuntime, line: &str, json: bool) {
    let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
    let cmd = if cmd == "/part" { "/leave" } else { cmd };
    let room = normalize_room_name(arg.trim());
    let mut data = json!({"type":"command","command":&cmd[1..]});
    let text = match cmd {
        "/join" | "/leave" if arg.is_empty() => {
            data["error"] = json!("missing room argument");
            format!("usage: {cmd} #channel")
        }
        "/join" | "/leave" => {
            let result = if cmd == "/join" {
                peer.join_room(room.clone()).await
            } else {
                peer.leave_room(room.clone()).await
            };
            data["room_id"] = json!(room);
            match result {
                Ok(()) => {
                    data["active_room"] = json!(peer.active_room);
                    if peer.active_room.is_empty() {
                        "No active channel".into()
                    } else {
                        format!("Active channel: {}", peer.active_room)
                    }
                }
                Err(e) => {
                    data["error"] = json!(e.to_string());
                    e.to_string()
                }
            }
        }
        "/room" if arg.is_empty() => {
            data["active_room"] = json!(peer.active_room);
            format!("Active channel: {}", peer.active_room)
        }
        "/room" => {
            let switched = peer.set_active_room(room.clone());
            data["room_id"] = json!(room);
            data["switched"] = json!(switched);
            if switched {
                format!("Active channel: {room}")
            } else {
                data["error"] = json!("not joined to room");
                format!("Use /join {room} first")
            }
        }
        "/rooms" => {
            let mut rooms = peer.joined_rooms.iter().collect::<Vec<_>>();
            rooms.sort();
            data["rooms"] = rooms
                .iter()
                .map(|r| json!({"room_id":r,"active":**r==peer.active_room}))
                .collect();
            rooms
                .iter()
                .map(|r| format!("{}{}", r, if **r == peer.active_room { " *" } else { "" }))
                .collect::<Vec<_>>()
                .join(" · ")
        }
        "/help" => {
            let usages = [
                "/join #channel",
                "/part #channel",
                "/leave #channel",
                "/room [#channel]",
                "/rooms",
                "/help",
                "/quit",
            ];
            data["commands"] = usages
                .iter()
                .map(|u| json!({"name":u.split_whitespace().next(),"usage":u}))
                .collect();
            usages.join(" · ")
        }
        _ => {
            data["error"] = json!("unknown command");
            "Unknown command · /help for commands".into()
        }
    };
    show(json, &data, text);
}
