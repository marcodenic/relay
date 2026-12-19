use crate::session::{Directory, Failure, INTERNAL, Shared, Token, now, validate};
use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

type Output = Result<Json<Value>, Failure>;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/channels", get(list))
        .route("/names", get(names))
        .route("/join", post(join))
        .route("/part", post(part))
}

// Cache the public snapshot so homepage traffic cannot trigger a database scan per visit.
pub async fn stats(State(session): State<Shared>) -> Result<impl IntoResponse, Failure> {
    let mut cache = session.stats.lock().await;
    let data = match cache.as_ref() {
        Some((at, data)) if at.elapsed() < Duration::from_secs(5) => data.clone(),
        _ => {
            let data = session
                .run(|db| {
                    let online = db
                        .members
                        .values()
                        .filter(|m| m.online())
                        .map(|m| m.identity.pubkey_bytes())
                        .collect::<HashSet<_>>();
                    let channels = db.inbox.active_channels(&online).map_err(|_| INTERNAL)?;
                    Ok(Bytes::from(
                        json!({"online":online.len(),"channels":channels}).to_string(),
                    ))
                })
                .await?;
            *cache = Some((Instant::now(), data.clone()));
            data
        }
    };
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        data,
    ))
}

#[derive(Deserialize)]
pub struct Channel {
    pub channel: String,
}

impl Channel {
    pub fn normalized(self) -> Result<String, Failure> {
        let name = self
            .channel
            .strip_prefix('#')
            .ok_or((StatusCode::BAD_REQUEST, "use #channel"))?;
        validate(name)?;
        Ok(self.channel.to_ascii_lowercase())
    }
}

pub fn members(db: &Directory, key: &Token, channel: &str) -> Result<HashSet<Vec<u8>>, Failure> {
    let keys = db.inbox.members(channel).map_err(|_| INTERNAL)?;
    if !keys.contains(&db.member(key)?.identity.pubkey_bytes()) {
        return Err((StatusCode::FORBIDDEN, "join this channel first"));
    }
    Ok(keys)
}

async fn list(State(session): State<Shared>, Extension(key): Extension<Token>) -> Output {
    session.run(move |db| {
        let joined=db.inbox.joined(&db.member(&key)?.identity.pubkey_bytes()).map_err(|_|INTERNAL)?;
        let channels=db.inbox.channels().map_err(|_|INTERNAL)?.into_iter()
            .map(|(name,count)|json!({"name":name,"members":count,"joined":joined.contains(&name)})).collect::<Vec<_>>();
        Ok(Json(json!({"channels":channels})))
    }).await
}

async fn names(
    State(session): State<Shared>,
    Extension(key): Extension<Token>,
    Query(q): Query<Channel>,
) -> Output {
    let channel = q.normalized()?;
    session
        .run(move |db| {
            let keys = members(db, &key, &channel)?;
            let mut names = Vec::new();
            let mut online = Vec::new();
            for m in db
                .members
                .values()
                .filter(|m| m.expires > now() && keys.contains(&m.identity.pubkey_bytes()))
            {
                names.push(&m.name);
                if m.online() {
                    online.push(&m.name);
                }
            }
            names.sort();
            online.sort();
            Ok(Json(
                json!({"channel":channel,"names":names,"online":online}),
            ))
        })
        .await
}

impl Directory {
    // Route live events only to fellow members, never through public history.
    pub fn announce(&self, room: &str, actor: &[u8], kind: &str, name: &str, new: Option<&str>) {
        let Ok(keys) = self.inbox.members(room) else {
            return;
        };
        let mut data = json!({"type":kind,"channel":room,"name":name});
        if let Some(new) = new {
            data["new_name"] = json!(new);
        }
        let frame: Arc<str> = data.to_string().into();
        for m in self
            .members
            .values()
            .filter(|m| m.presence.receiver_count() > 0)
        {
            let key = m.identity.pubkey_bytes();
            if key != actor && keys.contains(&key) {
                let _ = m.presence.send(frame.clone());
            }
        }
    }
}

async fn join(
    State(session): State<Shared>,
    Extension(key): Extension<Token>,
    Json(q): Json<Channel>,
) -> Output {
    let channel = q.normalized()?;
    session
        .run(move |db| {
            let member = db.member(&key)?.identity.pubkey_bytes();
            let joined = db.inbox.joined(&member).map_err(|_| INTERNAL)?;
            if !joined.contains(&channel) {
                if joined.len() >= 16 {
                    return Err((StatusCode::CONFLICT, "leave another channel first"));
                }
                db.inbox.join(&member, &channel).map_err(|_| INTERNAL)?;
                db.announce(&channel, &member, "join", &db.member(&key)?.name, None);
            }
            Ok(Json(json!({"channel":channel})))
        })
        .await
}

async fn part(
    State(session): State<Shared>,
    Extension(key): Extension<Token>,
    Json(q): Json<Channel>,
) -> Output {
    let channel = q.normalized()?;
    session
        .run(move |db| {
            let member = db.member(&key)?.identity.pubkey_bytes();
            if db
                .inbox
                .joined(&member)
                .map_err(|_| INTERNAL)?
                .contains(&channel)
            {
                db.inbox.part(&member, &channel).map_err(|_| INTERNAL)?;
                db.announce(&channel, &member, "part", &db.member(&key)?.name, None);
            }
            Ok(Json(json!({"channel":channel})))
        })
        .await
}
