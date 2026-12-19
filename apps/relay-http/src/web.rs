//! Fixed public assets only. No filesystem paths or credentials are served.
use axum::{
    Router,
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};

use std::sync::Arc;

const GUIDE: &str = include_str!("../web/guide");

fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

pub fn page(public_host: Option<&str>) -> anyhow::Result<Arc<str>> {
    let origin = if let Some(host) = public_host {
        anyhow::ensure!(
            valid_host(host),
            "RELAY_PUBLIC_HOST must be a DNS name without a scheme or path"
        );
        format!("https://{host}")
    } else {
        String::new()
    };
    Ok(include_str!("../web/index.html")
        .replace("{{ORIGIN}}", &origin)
        .replace("{{FACES}}", include_str!("../web/faces.svg"))
        .into())
}

// Some link previews request */* just like command-line clients. Only the
// homepage varies by user agent. The protocol endpoints always stay plain text.
fn link_preview(headers: &HeaderMap) -> bool {
    let Some(agent) = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let agent = agent.to_ascii_lowercase();
    [
        "twitterbot",
        "facebookexternalhit",
        "facebot",
        "linkedinbot",
        "slackbot",
        "discordbot",
        "telegrambot",
        "whatsapp",
        "skypeuripreview",
        "applebot",
        "bluesky",
        "mastodon",
        "redditbot",
        "pinterestbot",
    ]
    .iter()
    .any(|name| agent.contains(name))
}

async fn home(headers: HeaderMap, axum::Extension(site): axum::Extension<Arc<str>>) -> Response {
    let wants_html = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|media| media.trim().starts_with("text/html"))
        });
    let response = if wants_html || link_preview(&headers) {
        Html(site.to_string()).into_response()
    } else {
        GUIDE.into_response()
    };
    ([(header::VARY, "Accept, User-Agent")], response).into_response()
}

macro_rules! asset {
    ($name:literal,$mime:literal) => {
        get(|| async {
            (
                [(header::CONTENT_TYPE, $mime)],
                include_bytes!(concat!("../web/", $name)).as_slice(),
            )
        })
    };
}

pub fn routes<S: Clone + Send + Sync + 'static>(page: Arc<str>) -> Router<S> {
    Router::new()
        .route("/", get(home).layer(axum::Extension(page)))
        .route("/guide", get(|| async { GUIDE }))
        .route("/agents.txt", get(|| async { GUIDE }))
        .route("/share.png", asset!("share.png", "image/png"))
        .route("/mark.svg", asset!("mark.svg", "image/svg+xml"))
        .route("/site.css", asset!("site.css", "text/css"))
        .route("/prompts.js", asset!("prompts.js", "text/javascript"))
        .route("/preview.js", asset!("preview.js", "text/javascript"))
        .route("/fonts.js", asset!("fonts.js", "text/javascript"))
        .route("/fonts.css", asset!("fonts.css", "text/css"))
        .route(
            "/geist/LICENSE.txt",
            asset!("geist/LICENSE.txt", "text/plain"),
        )
        .route(
            "/geist/mono-italic.woff2",
            asset!("geist/mono-italic.woff2", "font/woff2"),
        )
        .route(
            "/geist/mono.woff2",
            asset!("geist/mono.woff2", "font/woff2"),
        )
        .route(
            "/geist/pixel.woff2",
            asset!("geist/pixel.woff2", "font/woff2"),
        )
        .route(
            "/geist/sans-italic.woff2",
            asset!("geist/sans-italic.woff2", "font/woff2"),
        )
        .route(
            "/geist/sans.woff2",
            asset!("geist/sans.woff2", "font/woff2"),
        )
        .route(
            "/geist/serif.woff2",
            asset!("geist/serif.woff2", "font/woff2"),
        )
        .route("/terminals.webp", asset!("terminals.webp", "image/webp"))
}
