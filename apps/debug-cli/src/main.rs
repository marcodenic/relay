use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use clap::Parser;
use relay_app_services::{AppConfig, AppRuntime, start};
use relay_core_model::{
    ChatEvent, EventKind, NetworkEvent, NetworkStatus, RoomMessage, SendOutcome,
};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::select;
use tracing_subscriber::{EnvFilter, fmt};

const SEND_FLUSH_GRACE: Duration = Duration::from_secs(1);

/// Normalize a room name to `#channel` convention (CLI UX only).
/// Both `lobby` and `#lobby` become `#lobby`.
fn normalize_room_name(name: &str) -> String {
    let stripped = name.strip_prefix('#').unwrap_or(name);
    format!("#{stripped}")
}

#[derive(Debug, Parser)]
#[command(
    name = "relay-debug-cli",
    about = "Terminal-first debug client for the relay workspace"
)]
struct Cli {
    #[arg(long, default_value = "guest")]
    nickname: String,
    #[arg(long, default_value = "#global")]
    room: String,
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// Directory for persistent state (identity key, etc.).
    /// If unset, an ephemeral identity is generated.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Run without reading stdin. The node stays alive for listening/diagnostics.
    #[arg(long)]
    no_stdin: bool,
    /// Emit JSON lines for startup, status, log, message, and send-result output.
    #[arg(long)]
    json: bool,
    /// Send a single message and exit with a real publish result.
    #[arg(long)]
    send: Option<String>,
    /// Maximum time to wait for a connected peer before `--send` fails.
    #[arg(long, default_value_t = 15)]
    send_timeout_secs: u64,
    /// Multiaddress(es) to dial on startup (e.g. /ip4/1.2.3.4/tcp/9000).
    /// Can be specified multiple times.
    #[arg(long)]
    dial: Vec<String>,
    /// Rendezvous server multiaddress (must include /p2p/<peer_id>).
    /// Can be specified multiple times.
    #[arg(long)]
    rendezvous: Vec<String>,
    /// Namespace for rendezvous registration and discovery.
    #[arg(long, default_value = "relay-global")]
    rendezvous_namespace: String,
    /// Relay server multiaddress (must include /p2p/<peer_id>).
    /// Can be specified multiple times.
    #[arg(long)]
    relay: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputMode {
    Text,
    Json,
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<ExitCode> {
    fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| {
            EnvFilter::new("warn,relay_debug_cli=info,relay_network=info,relay_app_services=info")
        }))
        .with_target(false)
        .without_time()
        .init();

    let cli = Cli::parse();
    let output_mode = if cli.json {
        OutputMode::Json
    } else {
        OutputMode::Text
    };
    let is_send_mode = cli.send.is_some();

    let rendezvous_enabled = !cli.rendezvous.is_empty();
    let relay_enabled = !cli.relay.is_empty();

    let mut runtime = start(AppConfig {
        nickname: cli.nickname,
        listen_port: cli.port,
        room_id: normalize_room_name(&cli.room),
        data_dir: cli.data_dir,
        dial_addresses: cli.dial,
        rendezvous_addresses: cli.rendezvous,
        rendezvous_namespace: cli.rendezvous_namespace,
        rendezvous_enabled,
        relay_addresses: cli.relay,
        relay_enabled,
    })
    .await?;

    print_startup(
        output_mode,
        &runtime,
        cli.no_stdin || is_send_mode,
        is_send_mode,
    );
    print_status(output_mode, runtime.status_rx.borrow().clone());
    print_replay(output_mode, &runtime.recent_events);

    if let Some(text) = cli.send {
        return run_send_mode(
            &mut runtime,
            text,
            Duration::from_secs(cli.send_timeout_secs),
            output_mode,
        )
        .await;
    }

    let read_stdin = !cli.no_stdin;
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();

    loop {
        select! {
            changed = runtime.status_rx.changed() => {
                if changed.is_err() {
                    return Err(anyhow!("status channel closed"));
                }
                print_status(output_mode, runtime.status_rx.borrow().clone());
            }
            maybe_event = runtime.log_rx.recv() => {
                match maybe_event {
                    Some(event) => print_log(output_mode, &event),
                    None => return Err(anyhow!("log channel closed")),
                }
            }
            maybe_msg = runtime.message_rx.recv() => {
                match maybe_msg {
                    Some(msg) => print_message(output_mode, &msg, "live"),
                    None => return Err(anyhow!("message channel closed")),
                }
            }
            line = lines.next_line(), if read_stdin => {
                match line {
                    Ok(Some(text)) if !text.is_empty() => {
                        if text.starts_with('/') {
                            handle_slash_command(&mut runtime, &text, output_mode).await;
                        } else {
                            runtime.queue_message(text).await?;
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(error) => return Err(error.into()),
                }
            }
            signal = tokio::signal::ctrl_c() => {
                signal?;
                print_shutdown(output_mode, "signal");
                break;
            }
        }
    }

    Ok(ExitCode::SUCCESS)
}

async fn run_send_mode(
    runtime: &mut AppRuntime,
    text: String,
    timeout: Duration,
    output_mode: OutputMode,
) -> Result<ExitCode> {
    let deadline = Instant::now() + timeout;

    loop {
        if runtime.status_rx.borrow().connected_peers > 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let mesh_wait = Duration::from_secs(3).min(remaining);
            if !wait_with_updates(runtime, mesh_wait, output_mode).await? {
                return Ok(ExitCode::FAILURE);
            }

            let send_result = runtime.send_message(text.clone()).await?;
            let exit_code = if send_result.is_success() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
            if send_result.is_success()
                && !wait_with_updates(runtime, SEND_FLUSH_GRACE, output_mode).await?
            {
                return Ok(ExitCode::FAILURE);
            }
            print_send_result(output_mode, &send_result);
            return Ok(exit_code);
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let send_result = SendOutcome::Failed {
                room_id: runtime.active_room.clone(),
                reason: format!(
                    "timed out waiting for a connected peer after {}s",
                    timeout.as_secs()
                ),
            };
            print_send_result(output_mode, &send_result);
            return Ok(ExitCode::FAILURE);
        }

        select! {
            changed = runtime.status_rx.changed() => {
                if changed.is_err() {
                    return Err(anyhow!("status channel closed"));
                }
                print_status(output_mode, runtime.status_rx.borrow().clone());
            }
            maybe_event = runtime.log_rx.recv() => {
                match maybe_event {
                    Some(event) => print_log(output_mode, &event),
                    None => return Err(anyhow!("log channel closed")),
                }
            }
            maybe_msg = runtime.message_rx.recv() => {
                match maybe_msg {
                    Some(msg) => print_message(output_mode, &msg, "live"),
                    None => return Err(anyhow!("message channel closed")),
                }
            }
            signal = tokio::signal::ctrl_c() => {
                signal?;
                print_shutdown(output_mode, "signal");
                return Ok(ExitCode::FAILURE);
            }
            _ = tokio::time::sleep(remaining) => {
                let send_result = SendOutcome::Failed {
                    room_id: runtime.active_room.clone(),
                    reason: format!(
                        "timed out waiting for a connected peer after {}s",
                        timeout.as_secs()
                    ),
                };
                print_send_result(output_mode, &send_result);
                return Ok(ExitCode::FAILURE);
            }
        }
    }
}

async fn wait_with_updates(
    runtime: &mut AppRuntime,
    duration: Duration,
    output_mode: OutputMode,
) -> Result<bool> {
    if duration.is_zero() {
        return Ok(true);
    }

    let deadline = Instant::now() + duration;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(true);
        }

        select! {
            changed = runtime.status_rx.changed() => {
                if changed.is_err() {
                    return Err(anyhow!("status channel closed"));
                }
                print_status(output_mode, runtime.status_rx.borrow().clone());
            }
            maybe_event = runtime.log_rx.recv() => {
                match maybe_event {
                    Some(event) => print_log(output_mode, &event),
                    None => return Err(anyhow!("log channel closed")),
                }
            }
            maybe_msg = runtime.message_rx.recv() => {
                match maybe_msg {
                    Some(msg) => print_message(output_mode, &msg, "live"),
                    None => return Err(anyhow!("message channel closed")),
                }
            }
            signal = tokio::signal::ctrl_c() => {
                signal?;
                print_shutdown(output_mode, "signal");
                return Ok(false);
            }
            _ = tokio::time::sleep(remaining) => return Ok(true),
        }
    }
}

async fn handle_slash_command(runtime: &mut AppRuntime, input: &str, output_mode: OutputMode) {
    let parts: Vec<&str> = input.splitn(2, ' ').collect();
    let cmd = parts[0];
    let arg = parts.get(1).map(|s| s.trim()).unwrap_or("");

    match cmd {
        "/join" => {
            if arg.is_empty() {
                match output_mode {
                    OutputMode::Text => println!("usage: /join <room>"),
                    OutputMode::Json => print_json_line(json!({
                        "type": "command", "command": "join",
                        "error": "missing room argument",
                    })),
                }
                return;
            }
            let room = normalize_room_name(arg);
            match runtime.join_room(room.clone()).await {
                Ok(()) => match output_mode {
                    OutputMode::Text => println!("joined room {room} (now active)"),
                    OutputMode::Json => print_json_line(json!({
                        "type": "command", "command": "join",
                        "room_id": room, "active_room": runtime.active_room,
                    })),
                },
                Err(e) => match output_mode {
                    OutputMode::Text => println!("failed to join room: {e}"),
                    OutputMode::Json => print_json_line(json!({
                        "type": "command", "command": "join",
                        "room_id": room, "error": format!("{e}"),
                    })),
                },
            }
        }
        "/leave" => {
            if arg.is_empty() {
                match output_mode {
                    OutputMode::Text => println!("usage: /leave <room>"),
                    OutputMode::Json => print_json_line(json!({
                        "type": "command", "command": "leave",
                        "error": "missing room argument",
                    })),
                }
                return;
            }
            let room = normalize_room_name(arg);
            match runtime.leave_room(room.clone()).await {
                Ok(()) => match output_mode {
                    OutputMode::Text => {
                        println!("left room {room}");
                        if !runtime.active_room.is_empty() {
                            println!("active room is now {}", runtime.active_room);
                        } else {
                            println!("warning: not subscribed to any room");
                        }
                    }
                    OutputMode::Json => print_json_line(json!({
                        "type": "command", "command": "leave",
                        "room_id": room, "active_room": runtime.active_room,
                    })),
                },
                Err(e) => match output_mode {
                    OutputMode::Text => println!("failed to leave room: {e}"),
                    OutputMode::Json => print_json_line(json!({
                        "type": "command", "command": "leave",
                        "room_id": room, "error": format!("{e}"),
                    })),
                },
            }
        }
        "/room" => {
            if arg.is_empty() {
                match output_mode {
                    OutputMode::Text => println!("active room: {}", runtime.active_room),
                    OutputMode::Json => print_json_line(json!({
                        "type": "command", "command": "room",
                        "active_room": runtime.active_room,
                    })),
                }
            } else {
                let room = normalize_room_name(arg);
                if runtime.set_active_room(room.clone()) {
                    match output_mode {
                        OutputMode::Text => println!("switched to room {room}"),
                        OutputMode::Json => print_json_line(json!({
                            "type": "command", "command": "room",
                            "room_id": room, "switched": true,
                        })),
                    }
                } else {
                    match output_mode {
                        OutputMode::Text => {
                            println!("not joined to room {room} — use /join {room} first")
                        }
                        OutputMode::Json => print_json_line(json!({
                            "type": "command", "command": "room",
                            "room_id": room, "switched": false,
                            "error": "not joined to room",
                        })),
                    }
                }
            }
        }
        "/rooms" => {
            let mut rooms: Vec<&String> = runtime.joined_rooms.iter().collect();
            rooms.sort();
            match output_mode {
                OutputMode::Text => {
                    if rooms.is_empty() {
                        println!("not subscribed to any rooms");
                    } else {
                        for room in &rooms {
                            let marker = if **room == runtime.active_room {
                                " (active)"
                            } else {
                                ""
                            };
                            println!("  {room}{marker}");
                        }
                    }
                }
                OutputMode::Json => {
                    let list: Vec<serde_json::Value> = rooms
                        .iter()
                        .map(|r| {
                            json!({
                                "room_id": r,
                                "active": **r == runtime.active_room,
                            })
                        })
                        .collect();
                    print_json_line(json!({
                        "type": "command", "command": "rooms",
                        "rooms": list,
                    }));
                }
            }
        }
        "/help" => match output_mode {
            OutputMode::Text => {
                println!("commands:");
                println!("  /join <room>   — subscribe to a room and set it active");
                println!("  /leave <room>  — unsubscribe from a room");
                println!("  /room [room]   — show or switch the active room");
                println!("  /rooms         — list all subscribed rooms");
                println!("  /help          — show this help");
            }
            OutputMode::Json => print_json_line(json!({
                "type": "command", "command": "help",
                "commands": [
                    {"name": "/join",  "usage": "/join <room>",  "description": "subscribe to a room and set it active"},
                    {"name": "/leave", "usage": "/leave <room>", "description": "unsubscribe from a room"},
                    {"name": "/room",  "usage": "/room [room]",  "description": "show or switch the active room"},
                    {"name": "/rooms", "usage": "/rooms",        "description": "list all subscribed rooms"},
                    {"name": "/help",  "usage": "/help",         "description": "show this help"},
                ],
            })),
        },
        _ => match output_mode {
            OutputMode::Text => println!("unknown command: {cmd} — type /help for commands"),
            OutputMode::Json => print_json_line(json!({
                "type": "command", "command": cmd,
                "error": "unknown command",
            })),
        },
    }
}

fn print_startup(
    output_mode: OutputMode,
    runtime: &AppRuntime,
    non_interactive: bool,
    send_mode: bool,
) {
    let pubkey_hex = hex_string(&runtime.pubkey);

    match output_mode {
        OutputMode::Text => {
            println!(
                "relay debug client — peer {} pubkey {}",
                runtime.local_peer_id, pubkey_hex
            );
            if send_mode {
                println!("running in single-send mode");
            } else if non_interactive {
                println!("running in non-interactive mode (Ctrl-C to stop)");
            } else {
                println!("type a message and press Enter to send (Ctrl-C to stop)");
            }
        }
        OutputMode::Json => print_json_line(json!({
            "type": "startup",
            "peer_id": runtime.local_peer_id,
            "pubkey": pubkey_hex,
            "room_id": runtime.active_room,
            "non_interactive": non_interactive,
            "send_mode": send_mode,
        })),
    }
}

fn print_replay(output_mode: OutputMode, events: &[ChatEvent]) {
    let replay_events = events
        .iter()
        .filter(|event| event.kind == EventKind::Message);

    match output_mode {
        OutputMode::Text => {
            let replay_events = replay_events.collect::<Vec<_>>();
            if replay_events.is_empty() {
                return;
            }

            println!("--- replaying {} stored event(s) ---", replay_events.len());
            for event in replay_events {
                let nickname = if event.nickname.is_empty() {
                    short_hex(&event.author_pubkey)
                } else {
                    event.nickname.clone()
                };
                let content = String::from_utf8_lossy(&event.body);
                println!("<{nickname}> {content}");
            }
            println!("--- end of replay ---");
        }
        OutputMode::Json => {
            for event in replay_events {
                let content = String::from_utf8_lossy(&event.body);
                let nickname = if event.nickname.is_empty() {
                    short_hex(&event.author_pubkey)
                } else {
                    event.nickname.clone()
                };
                print_json_line(json!({
                    "type": "message",
                    "source": "replay",
                    "room_id": event.room_id,
                    "nickname": nickname,
                    "content": content,
                }));
            }
        }
    }
}

fn print_status(output_mode: OutputMode, status: NetworkStatus) {
    match output_mode {
        OutputMode::Text => println!(
            "status> mode={} relay={} peers={}",
            status.connection_mode, status.relay_enabled, status.connected_peers,
        ),
        OutputMode::Json => print_json_line(json!({
            "type": "status",
            "status": status,
        })),
    }
}

fn print_log(output_mode: OutputMode, event: &NetworkEvent) {
    match output_mode {
        OutputMode::Text => println!("info> {event}"),
        OutputMode::Json => print_json_line(json!({
            "type": "log",
            "event": event,
        })),
    }
}

fn print_message(output_mode: OutputMode, message: &RoomMessage, source: &str) {
    match output_mode {
        OutputMode::Text => println!("<{}> {}", message.nickname, message.content),
        OutputMode::Json => print_json_line(json!({
            "type": "message",
            "source": source,
            "message": message,
        })),
    }
}

fn print_send_result(output_mode: OutputMode, result: &SendOutcome) {
    match output_mode {
        OutputMode::Text => match result {
            SendOutcome::Published {
                room_id,
                event_id,
                seq,
                lamport_ts,
            } => println!(
                "send> published room={room_id} event={event_id} seq={seq} lamport={lamport_ts}"
            ),
            SendOutcome::Failed { room_id, reason } => {
                println!("send> failed room={room_id} reason={reason}");
            }
        },
        OutputMode::Json => print_json_line(json!({
            "type": "send_result",
            "result": result,
        })),
    }
}

fn print_shutdown(output_mode: OutputMode, reason: &str) {
    match output_mode {
        OutputMode::Text => println!("\nshutting down"),
        OutputMode::Json => print_json_line(json!({
            "type": "shutdown",
            "reason": reason,
        })),
    }
}

fn print_json_line(value: serde_json::Value) {
    println!(
        "{}",
        serde_json::to_string(&value).expect("JSON output serialization should succeed")
    );
}

fn short_hex(bytes: &[u8]) -> String {
    bytes.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn hex_string(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
