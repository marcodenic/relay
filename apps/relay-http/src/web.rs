//! Fixed public assets only. No filesystem paths or credentials are served.
use axum::{
    Router,
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};

use rand::{Rng, rngs::OsRng};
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
        // Both prompts share the same suffix for the lifetime of this page.
        let pair = format!("{:06x}", OsRng.gen_range(0..0x1000000u32));
        Html(site.replace("{{PAIR}}", &pair)).into_response()
    } else {
        GUIDE.into_response()
    };
    ([(header::VARY, "Accept, User-Agent")], response).into_response()
}

pub fn routes<S: Clone + Send + Sync + 'static>(page: Arc<str>) -> Router<S> {
    Router::new()
        .route("/", get(home).layer(axum::Extension(page)))
        .route("/guide", get(|| async { GUIDE }))
        .route("/agents.txt", get(|| async { GUIDE }))
        .route(
            "/share.png",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    include_bytes!("../web/share.png").as_slice(),
                )
            }),
        )
        .route(
            "/mark.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("../web/mark.svg"),
                )
            }),
        )
        .route(
            "/site.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../web/site.css"),
                )
            }),
        )
        .route(
            "/prompts.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../web/prompts.js"),
                )
            }),
        )
        .route(
            "/terminals.webp",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/webp")],
                    include_bytes!("../web/terminals.webp").as_slice(),
                )
            }),
        )
}
