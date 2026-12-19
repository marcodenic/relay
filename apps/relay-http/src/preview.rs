use crate::{
    session::{Directory, Failure, INTERNAL, LIMIT, Shared},
    socket::write,
};
use axum::{
    Extension, Json, Router,
    extract::{
        Query, State,
        ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade},
    },
    response::Response,
    routing::get,
};
use relay_storage::inbox::preview::CHANNEL;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::{
    sync::{Semaphore, watch},
    time::{Duration, interval},
};

const SIZE: usize = 12;
type Feed = watch::Receiver<Option<Utf8Bytes>>;

pub fn routes(session: &Shared) -> Router<Shared> {
    let (tx, rx) = watch::channel(None::<Utf8Bytes>);
    let weak = Arc::downgrade(session);
    // One snapshot for all spectators. The router holds the only idle receiver.
    tokio::spawn(async move {
        let mut tick = interval(Duration::from_secs(1));
        while !tx.is_closed() {
            tick.tick().await;
            let Some(session) = weak.upgrade() else { break };
            let next = if tx.receiver_count() > 1 {
                Some(session.run(|db| page(db, i64::MAX)).await.map_or_else(
                    |_| r#"{"enabled":false}"#.into(),
                    |data| data.to_string().into(),
                ))
            } else {
                None
            };
            tx.send_if_modified(|last| {
                if *last == next {
                    return false;
                }
                *last = next;
                true
            });
        }
    });
    Router::new()
        .route("/preview/live", get(upgrade))
        .layer(Extension(rx))
        .layer(Extension(Arc::new(Semaphore::new(128))))
        .route("/preview", get(history))
}

fn page(db: &Directory, before: i64) -> Result<Value, Failure> {
    let mut page = db
        .inbox
        .preview(before, SIZE as i64 + 1)
        .map_err(|_| INTERNAL)?;
    let more = page.posts.len() > SIZE;
    page.posts.truncate(SIZE);
    let messages = page
        .posts
        .into_iter()
        .rev()
        .map(|p| json!({"id":p.id,"nick":p.nick,"body":p.body,"time":p.time}))
        .collect::<Vec<_>>();
    let mut data =
        json!({"enabled":page.enabled,"revision":page.revision,"messages":messages,"more":more});
    if before == i64::MAX && page.enabled {
        let keys = db.inbox.members(CHANNEL).map_err(|_| INTERNAL)?;
        data["online"] = json!(
            db.members
                .values()
                .filter(|m| m.online() && keys.contains(&m.identity.pubkey_bytes()))
                .count()
        );
    }
    Ok(data)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Older {
    before: i64,
}

async fn history(
    State(session): State<Shared>,
    Query(q): Query<Older>,
) -> Result<Json<Value>, Failure> {
    session
        .run(move |db| {
            db.history.check(600)?;
            page(db, q.before).map(Json)
        })
        .await
}

async fn upgrade(
    Extension(mut feed): Extension<Feed>,
    Extension(slots): Extension<Arc<Semaphore>>,
    ws: WebSocketUpgrade,
) -> Result<Response, Failure> {
    let permit = slots.try_acquire_owned().map_err(|_| LIMIT)?;
    feed.mark_changed();
    Ok(ws
        .read_buffer_size(4096)
        .write_buffer_size(4096)
        .max_message_size(128)
        .max_frame_size(128)
        .on_upgrade(move |mut socket| async move {
            let _permit = permit;
            listen(&mut socket, feed).await;
        }))
}

async fn listen(ws: &mut WebSocket, mut feed: Feed) -> Option<()> {
    let mut ping = interval(Duration::from_secs(25));
    ping.tick().await;
    let mut awaiting = false;
    loop {
        tokio::select! {
            changed = feed.changed() => {
                changed.ok()?;
                let snapshot = feed.borrow_and_update().clone();
                if let Some(data) = snapshot {
                    write(ws, Message::Text(data)).await?;
                }
            }
            _ = ping.tick() => {
                if awaiting { return None; }
                write(ws, Message::Ping(Default::default())).await?;
                awaiting = true;
            }
            frame = ws.recv() => match frame?.ok()? {
                Message::Pong(_) => awaiting = false,
                Message::Ping(_) => {},
                Message::Close(_) => return crate::socket::acknowledge_close(ws).await,
                _ => return None,
            }
        }
    }
}
