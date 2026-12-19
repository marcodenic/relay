use std::sync::Arc;
use std::time::Duration;

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Query, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use relay_crypto::build_chat_event;
use relay_storage::inbox::InboxError;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use crate::session::{Failure, INTERNAL, INVALID, Member, Shared, Token, digest, now};
use tokio::sync::watch;
type Output = Result<Json<Value>, Failure>;

pub fn router(session: Shared, page: Arc<str>) -> Router {
    Router::new()
        .merge(crate::channels::routes())
        .route("/nick", post(nick))
        .route("/whoami", get(whoami))
        .route("/who", get(who))
        .route("/rotate", post(rotate))
        .route("/session", delete(release))
        .route("/messages", get(read).post(send))
        .route_layer(middleware::from_fn_with_state(session.clone(), authorize))
        .route("/stats", get(crate::channels::stats))
        .merge(crate::preview::routes(&session))
        .route("/register", post(register))
        .route("/ws", get(crate::socket::upgrade))
        .merge(crate::web::routes(page))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .layer(middleware::from_fn(protect_response))
        .with_state(session)
}

async fn protect_response(request: Request, next: Next) -> Response {
    // Local clients connect directly. Cloudflare sets this header for tunneled requests.
    let mut response = if request
        .headers()
        .get("x-forwarded-proto")
        .is_some_and(|p| p != "https")
    {
        (StatusCode::FORBIDDEN, "Use HTTPS").into_response()
    } else {
        next.run(request).await
    };
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY,header::HeaderValue::from_static(
        "default-src 'none'; connect-src 'self'; font-src 'self'; img-src 'self'; style-src 'self'; script-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
    ));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(
        header::STRICT_TRANSPORT_SECURITY,
        header::HeaderValue::from_static("max-age=86400"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

async fn authorize(
    State(session): State<Shared>,
    mut request: Request,
    next: Next,
) -> Result<Response, Failure> {
    let key = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(digest)
        .ok_or(INVALID)?;
    session.run(move |db| db.authenticate(key)).await?;
    request.extensions_mut().insert(key);
    tokio::time::timeout(Duration::from_secs(30), next.run(request))
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "request timed out"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    name: String,
}

async fn register(
    State(session): State<Shared>,
    Json(reg): Json<Registration>,
) -> Result<(StatusCode, Json<Value>), Failure> {
    let name = reg.name;
    let candidate = name.clone();
    let (token, expires) = session.run(move |db| db.register(candidate)).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"name":name,"token":token,"expires":expires})),
    ))
}

async fn nick(
    State(session): State<Shared>,
    Extension(key): Extension<Token>,
    Json(reg): Json<Registration>,
) -> Output {
    session
        .run(move |db| {
            db.rename(key, reg.name)?;
            Ok(Json(public(db.member(&key)?)))
        })
        .await
}

async fn rotate(State(session): State<Shared>, Extension(key): Extension<Token>) -> Output {
    let token = session.run(move |db| db.rotate(key)).await?;
    Ok(Json(json!({"token":token})))
}

async fn release(
    State(session): State<Shared>,
    Extension(key): Extension<Token>,
) -> Result<StatusCode, Failure> {
    session.run(move |db| db.release(key)).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn public(member: &Member) -> Value {
    json!({"name":member.name,"online":member.online(),"public_key":member.identity.pubkey_bytes(),"expires":member.expires})
}
async fn whoami(State(session): State<Shared>, Extension(key): Extension<Token>) -> Output {
    session
        .run(move |db| Ok(Json(public(db.member(&key)?))))
        .await
}
#[derive(Deserialize)]
struct Lookup {
    name: Option<String>,
}
async fn who(State(session): State<Shared>, Query(query): Query<Lookup>) -> Output {
    session
        .run(move |db| {
            if let Some(name) = query.name {
                return Ok(Json(public(db.lookup(&name)?)));
            }
            let mut online = db
                .members
                .values()
                .filter(|m| m.online())
                .map(|m| &m.name)
                .collect::<Vec<_>>();
            online.sort();
            Ok(Json(json!({"online":online})))
        })
        .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Post {
    to: String,
    body: String,
    reply_to: Option<i64>,
    key: Option<String>,
}

fn storage_error(error: InboxError) -> Failure {
    match error {
        InboxError::InvalidReply => (
            StatusCode::BAD_REQUEST,
            "reply_to must identify an incoming message",
        ),
        InboxError::Conflict => (
            StatusCode::CONFLICT,
            "key already used with different content",
        ),
        _ => INTERNAL,
    }
}

async fn send(
    State(session): State<Shared>,
    Extension(key): Extension<Token>,
    Json(post): Json<Post>,
) -> Output {
    if post.body.trim().is_empty()
        || post.body.len() > 4096
        || post
            .key
            .as_ref()
            .is_some_and(|k| k.trim().is_empty() || k.len() > 64)
    {
        return Err((StatusCode::BAD_REQUEST, "invalid body or key"));
    }
    session
        .run(move |db| {
            db.sends.check(300)?;
            let author = db.member(&key)?;
            let (room, recipient, notify) = if post.to.starts_with('#') {
                let room = crate::channels::Channel { channel: post.to }.normalized()?;
                let keys = crate::channels::members(db, &key, &room)?;
                let notify = db
                    .members
                    .iter()
                    .filter(|(k, m)| **k != key && keys.contains(&m.identity.pubkey_bytes()))
                    .map(|(_, m)| m.changed.clone())
                    .collect();
                (room, Vec::new(), notify)
            } else {
                let peer = db.lookup(&post.to)?;
                if peer.name == author.name {
                    return Err((StatusCode::BAD_REQUEST, "choose another recipient"));
                }
                let recipient = peer.identity.pubkey_bytes();
                let mut keys = [author.identity.pubkey_bytes(), recipient.clone()];
                keys.sort();
                use sha2::{Digest, Sha256};
                let room = format!("dm:{:x}", Sha256::digest(keys.concat()));
                (room, recipient, vec![peer.changed.clone()])
            };
            let seq = db.inbox.next_sequence().map_err(storage_error)?;
            let event =
                build_chat_event(&author.identity, &author.name, &room, seq, seq, post.body);
            let (id, event_id) = db
                .inbox
                .deliver(&recipient, post.reply_to, post.key.as_deref(), &event)
                .map_err(storage_error)?;
            for changed in notify {
                changed.send_replace(());
            }
            Ok(Json(json!({"status":"stored","id":id,"event_id":event_id})))
        })
        .await
}

pub struct Subscription {
    pub name: String,
    pub expires: i64,
    pub changed: watch::Receiver<()>,
    pub presence: tokio::sync::broadcast::Receiver<Arc<str>>,
}

pub async fn subscribe(session: &Shared, key: Token) -> Result<Subscription, Failure> {
    session
        .run(move |db| {
            let m = db.member(&key)?;
            Ok(Subscription {
                name: m.name.clone(),
                expires: m.expires,
                changed: m.changed.subscribe(),
                presence: m.presence.subscribe(),
            })
        })
        .await
}

pub async fn page(session: &Shared, key: Token, after: i64) -> Result<(Vec<Value>, i64), Failure> {
    session
        .run(move |db| {
            let member = db.member(&key)?;
            let messages = db
                .inbox
                .read(&member.identity.pubkey_bytes(), after)
                .map_err(storage_error)?;
            let next = messages.last().map_or(after, |m| m.id);
            let messages = messages
                .into_iter()
                .map(|m| {
                    json!({
                        "id":m.id,"event_id":m.event_id,"from":m.sender,"public_key":m.sender_key,
                        "channel":m.channel,"reply_to":m.reply_to,"body":String::from_utf8_lossy(&m.body)
                    })
                })
                .collect();
            Ok((messages, next))
        })
        .await
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Read {
    after: i64,
    wait: u64,
}

async fn read(
    State(session): State<Shared>,
    Extension(key): Extension<Token>,
    Query(query): Query<Read>,
) -> Output {
    if query.after < 0 || query.wait > 25 {
        return Err((
            StatusCode::BAD_REQUEST,
            "after must be nonnegative and wait must be 0-25",
        ));
    }
    let mut sub = subscribe(&session, key).await?;
    let deadline =
        Instant::now() + Duration::from_secs(query.wait.min((sub.expires - now()).max(0) as u64));
    loop {
        let (messages, next) = page(&session, key, query.after).await?;
        if !messages.is_empty() || Instant::now() >= deadline {
            return Ok(Json(json!({"messages":messages,"next":next})));
        }
        if let Ok(Err(_)) = timeout_at(deadline, sub.changed.changed()).await {
            return Err(INVALID);
        }
    }
}
