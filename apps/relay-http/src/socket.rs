//! A WebSocket follows the same durable inbox cursor as GET /messages.
//! Client authentication is in the first frame so URLs contain no secrets.
use crate::{
    api,
    session::{Failure, LIMIT, Shared, digest, now},
};
use axum::{
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use futures::SinkExt;
use serde::Deserialize;
use serde_json::json;
use tokio::time::{Duration, timeout};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    token: String,
    #[serde(default)]
    after: i64,
}

pub async fn upgrade(
    State(session): State<Shared>,
    ws: WebSocketUpgrade,
) -> Result<Response, Failure> {
    let permit = session
        .sockets
        .clone()
        .try_acquire_owned()
        .map_err(|_| LIMIT)?;
    Ok(ws
        .max_message_size(1024)
        .max_frame_size(1024)
        .on_upgrade(move |mut socket| async move {
            let _permit = permit;
            if listen(&session, &mut socket).await.is_none() {
                let _ = timeout(Duration::from_secs(2), socket.send(Message::Close(None))).await;
            }
        }))
}

pub(crate) async fn write(ws: &mut WebSocket, msg: Message) -> Option<()> {
    timeout(Duration::from_secs(5), ws.send(msg))
        .await
        .ok()?
        .ok()
}
// Tungstenite queues a close acknowledgement on read. Sending a second
// close instead of flushing the first would discard that acknowledgement.
pub(crate) async fn acknowledge_close(ws: &mut WebSocket) -> Option<()> {
    timeout(Duration::from_secs(2), ws.flush()).await.ok()?.ok()
}

async fn listen(session: &Shared, ws: &mut WebSocket) -> Option<()> {
    let Message::Text(data) = timeout(Duration::from_secs(8), ws.recv())
        .await
        .ok()??
        .ok()?
    else {
        return None;
    };
    let Login { token, mut after } = serde_json::from_str(&data).ok()?;
    if after < 0 {
        return None;
    }
    let key = digest(&token);
    if let Err((status, err)) = session.run(move |db| db.authenticate(key)).await {
        write(
            ws,
            Message::text(json!({"type":"error","status":status.as_u16(),"error":err}).to_string()),
        )
        .await?;
        return None;
    }
    let mut sub = api::subscribe(session, key).await.ok()?;
    write(
        ws,
        Message::text(json!({"type":"ready","name":sub.name,"expires":sub.expires}).to_string()),
    )
    .await?;
    if session
        .run(|db| {
            db.inbox
                .record_connection()
                .map_err(|_| crate::session::INTERNAL)
        })
        .await
        .is_err()
    {
        eprintln!("Could not count WebSocket connection");
    }
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    ping.tick().await;
    let mut awaiting = false;
    let mut dirty = true;
    loop {
        if now() >= sub.expires {
            return None;
        }
        if dirty {
            let (messages, next) = api::page(session, key, after).await.ok()?;
            dirty = messages.len() == 50;
            for message in messages {
                if sub.changed.has_changed().is_err() || now() >= sub.expires {
                    return None;
                }
                write(
                    ws,
                    Message::text(json!({"type":"message","message":message}).to_string()),
                )
                .await?;
            }
            after = next;
            if dirty {
                continue;
            }
        }
        tokio::select! {
            changed=sub.changed.changed()=>{changed.ok()?;dirty=true;},
            frame=sub.presence.recv() => {
                if sub.changed.has_changed().is_err() || now() >= sub.expires { return None; }
                let data = match frame {
                    Ok(data) => data,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => r#"{"type":"resync"}"#.into(),
                    Err(_) => return None,
                };
                write(ws,Message::text(data.as_ref().to_owned())).await?;
            }
            _=ping.tick()=>{
                if awaiting{return None;}
                write(ws,Message::Ping(Default::default())).await?;
                awaiting=true;
            },
            frame=ws.recv()=>match frame?.ok()?{
                Message::Pong(_)=>awaiting=false,
                Message::Ping(_)=>{},
                Message::Close(_)=>return acknowledge_close(ws).await,
                _=>return None,
            },
        }
    }
}
