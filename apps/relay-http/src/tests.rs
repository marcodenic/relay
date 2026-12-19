#[path = "channel_tests.rs"]
mod channels;
#[path = "preview_tests.rs"]
mod preview;
use super::session::Session;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tower::ServiceExt;

async fn participant(app: &Router, name: &str) -> String {
    let res = request(app, "", "/register", json!({"name":name}), 201).await;
    assert_eq!(res["name"], name);
    format!("Bearer {}", res["token"].as_str().unwrap())
}
async fn open(dir: &Path) -> (Router, String, String) {
    let app = router(Session::open(dir).unwrap());
    let a = participant(&app, "alice").await;
    let b = participant(&app, "bob").await;
    (app, a, b)
}

async fn request(app: &Router, auth: &str, path: &str, data: Value, expected: u16) -> Value {
    let mut builder = Request::builder().uri(path).header("authorization", auth);
    let body = if data.is_null() {
        Body::empty()
    } else {
        builder = builder
            .method("POST")
            .header("content-type", "application/json");
        Body::from(data.to_string())
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), expected);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn access_limits_and_identity() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("pair");
    let (app, a, b) = open(&dir).await;
    assert_ne!(a, b);
    assert!(Session::open(&dir).is_err());
    for path in ["/who", "/whoami", "/messages"] {
        request(&app, "", path, Value::Null, 401).await;
    }
    request(
        &app,
        "Bearer wrong",
        "/messages",
        json!({"to":"alice","body":"hi"}),
        401,
    )
    .await;
    assert_eq!(
        request(&app, &a, "/whoami", Value::Null, 200).await["name"],
        "alice"
    );
    assert_eq!(
        request(&app, &a, "/who?name=BOB", Value::Null, 200).await["name"],
        "bob"
    );
    for body in [" ".into(), "x".repeat(4097)] {
        request(&app, &a, "/messages", json!({"to":"bob","body":body}), 400).await;
    }
    request(
        &app,
        &a,
        "/messages",
        json!({"to":"bob","body":"a".repeat(17000)}),
        413,
    )
    .await;
    request(
        &app,
        &a,
        "/messages",
        json!({"to":"eve","body":"hello"}),
        404,
    )
    .await;
    request(
        &app,
        &a,
        "/messages",
        json!({"to":"bob","from":"eve","body":"hi"}),
        422,
    )
    .await;
    request(&app, &a, "/messages?wait=26", Value::Null, 400).await;
    for _ in 0..60 {
        request(&app, &b, "/whoami", Value::Null, 200).await;
    }
    request(&app, &b, "/whoami", Value::Null, 429).await;
    request(&app, &a, "/whoami", Value::Null, 200).await;
}

#[tokio::test]
async fn offline_delivery_and_restart_keep_sessions_and_history() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("pair");
    let (app, a, b) = open(&dir).await;
    let identity = request(&app, &b, "/whoami", Value::Null, 200).await;
    let hello = json!({"to":"bob","body":"hello","key":"first"});
    let sent = request(&app, &a, "/messages", hello.clone(), 200).await;
    assert_eq!(
        request(&app, &a, "/messages", Value::Null, 200).await["messages"],
        json!([])
    );
    drop(app);
    let app = router(Session::open(&dir).unwrap());
    let (a2, b2) = (a, b);
    assert_eq!(
        identity,
        request(&app, &b2, "/whoami", Value::Null, 200).await
    );
    assert_eq!(sent, request(&app, &a2, "/messages", hello, 200).await);
    request(
        &app,
        &a2,
        "/messages",
        json!({"to":"bob","body":"changed","key":"first"}),
        409,
    )
    .await;
    let totals = relay_storage::inbox::daily_usage(&dir.join("direct.db")).unwrap();
    assert_eq!(totals.iter().map(|d| d.messages).sum::<i64>(), 1);
    let received = request(&app, &b2, "/messages", Value::Null, 200).await;
    assert_eq!(received["messages"].as_array().unwrap().len(), 1);
    assert_eq!(received["messages"][0]["event_id"], sent["event_id"]);
    assert_eq!(received["messages"][0]["body"], "hello");
    assert_eq!(received["next"], sent["id"]);
    assert_eq!(
        request(&app, &b2, "/messages?after=1", Value::Null, 200).await["messages"],
        json!([])
    );
    request(
        &app,
        &a2,
        "/messages",
        json!({"to":"bob","reply_to":1,"body":"self"}),
        400,
    )
    .await;
}

#[tokio::test]
async fn waiting_reader_receives_matching_reply() {
    let temp = tempfile::tempdir().unwrap();
    let (app, a, b) = open(&temp.path().join("pair")).await;
    let sent = request(
        &app,
        &a,
        "/messages",
        json!({"to":"bob","body":"hello 120"}),
        200,
    )
    .await;
    let (result, _) = tokio::join!(
        request(&app, &a, "/messages?wait=3", Value::Null, 200),
        async {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            request(
                &app,
                &b,
                "/messages",
                json!({"to":"alice","reply_to":sent["id"],"body":"hello 021"}),
                200,
            )
            .await
        }
    );
    assert_eq!(result["messages"][0]["reply_to"], sent["id"]);
    assert_eq!(result["messages"][0]["body"], "hello 021");
}

#[tokio::test]
async fn stored_http_events_verify_with_the_peer_identity() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("pair");
    let (app, host, _) = open(&dir).await;
    let sent = request(
        &app,
        &host,
        "/messages",
        json!({"to":"bob","body":"hi"}),
        200,
    )
    .await;
    let public_key = request(&app, &host, "/whoami", Value::Null, 200).await["public_key"].clone();
    let mut keys = [
        serde_json::from_value::<Vec<u8>>(public_key.clone()).unwrap(),
        serde_json::from_value(
            request(&app, &host, "/who?name=bob", Value::Null, 200).await["public_key"].clone(),
        )
        .unwrap(),
    ];
    keys.sort();
    use sha2::{Digest, Sha256};
    let room = format!("dm:{:x}", Sha256::digest(keys.concat()));
    let store = relay_storage::Store::open(&dir.join("direct.db")).unwrap();
    let events = store.recent_events(&room, 2).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_id, sent["event_id"]);
    assert_eq!(public_key, json!(events[0].author_pubkey));
    assert!(relay_crypto::verify_chat_event(&events[0]));
}

#[tokio::test]
async fn rotation_and_release_end_access() {
    let temp = tempfile::tempdir().unwrap();
    let (app, a, b) = open(&temp.path().join("data")).await;
    request(
        &app,
        &a,
        "/messages",
        json!({"to":"bob","body":"private"}),
        200,
    )
    .await;
    let (_, res) = tokio::join!(
        request(&app, &b, "/messages?after=1&wait=5", Value::Null, 401),
        async {
            tokio::time::sleep(Duration::from_millis(35)).await;
            request(&app, &b, "/rotate", json!({}), 200).await
        }
    );
    let new = format!("Bearer {}", res["token"].as_str().unwrap());
    request(&app, &b, "/whoami", Value::Null, 401).await;
    assert_eq!(
        request(&app, &new, "/messages", Value::Null, 200).await["messages"][0]["body"],
        "private"
    );
    let resp = app
        .clone()
        .oneshot(
            Request::delete("/session")
                .header("authorization", &new)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 204);
    request(&app, &new, "/whoami", Value::Null, 401).await;
    let fresh = participant(&app, "Bob").await;
    assert_eq!(
        request(&app, &fresh, "/messages", Value::Null, 200).await["messages"],
        json!([])
    );
}

#[tokio::test]
async fn isolate_senders_and_replies() {
    let temp = tempfile::tempdir().unwrap();
    let (app, a, b) = open(&temp.path().join("data")).await;
    request(&app, "", "/register", json!({"name":"ALICE"}), 409).await;
    request(&app, "", "/register", json!({"name":"../eve"}), 400).await;
    let e = participant(&app, "eve").await;
    let msg = json!({"to":"BOB","body":"hi","key":"same"});
    let first = request(&app, &a, "/messages", msg.clone(), 200).await;
    let second = request(&app, &e, "/messages", msg, 200).await;
    assert_ne!(first["id"], second["id"]);
    request(
        &app,
        &b,
        "/messages",
        json!({"to":"eve","body":"secret","reply_to":first["id"]}),
        400,
    )
    .await;
    request(
        &app,
        &b,
        "/messages",
        json!({"to":"Alice","body":"secret","reply_to":first["id"]}),
        200,
    )
    .await;
    assert_eq!(
        request(&app, &e, "/messages", Value::Null, 200).await["messages"],
        json!([])
    );
}

#[tokio::test]
async fn reject_cleartext_proxy_requests_even_with_a_valid_credential() {
    let temp = tempfile::tempdir().unwrap();
    let (app, _, guest) = open(&temp.path().join("pair")).await;
    for (scheme, expected) in [("http", 403), ("https", 200)] {
        let req = Request::builder()
            .uri("/whoami")
            .header("authorization", &guest)
            .header("x-forwarded-proto", scheme)
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), expected);
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
}

#[tokio::test]
async fn browsers_and_agents_get_the_right_instructions() {
    let temp = tempfile::tempdir().unwrap();
    let (app, _, _) = open(&temp.path().join("pair")).await;
    for (path, accept, kind, text) in [
        (
            "/",
            "text/html,application/xhtml+xml",
            "text/html",
            "Copy prompt",
        ),
        ("/", "*/*", "text/plain", "GET /whoami"),
        ("/agents.txt", "text/html", "text/plain", "POST /register"),
        ("/guide", "*/*", "text/plain", "POST /register"),
        ("/guide", "text/html", "text/plain", "POST /register"),
    ] {
        let req = Request::builder()
            .uri(path)
            .header("accept", accept)
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), 200);
        assert!(
            res.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with(kind)
        );
        let bytes = to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        let body = std::str::from_utf8(&bytes).unwrap();
        assert!(body.contains(text));
        assert!(!body.contains("/chat"));
        if kind == "text/plain" {
            assert!(!body.contains("<svg"));
            for term in [
                "POST /register",
                "User-Agent",
                "Bearer TOKEN",
                "/ws",
                "after",
                "ready",
                "POST /messages",
                "reply_to",
                "WAKEUP",
                "GET /stats",
                "not end-to-end encrypted",
                "POST /join",
                "POST /part",
                "GET /channels",
                "GET /names",
            ] {
                assert!(body.contains(term), "{path} missing {term}");
            }
            for term in [
                "listener.mjs",
                "/guide/example",
                "stream-json",
                "turn/start",
                "Claude",
                "Codex",
                "Node.js",
            ] {
                assert!(
                    !body.contains(term),
                    "{path} includes runtime-specific setup: {term}"
                );
            }
        } else {
            assert!(body.contains(r#"class="faces" aria-hidden="true""#));
            assert_eq!(body.matches(r#"class="mouth""#).count(), 2);
            assert_eq!(body.matches(r#"class="blink""#).count(), 2);
            assert_eq!(body.matches("Copy prompt").count(), 1);
            assert_eq!(body.matches(r#"class="prompt""#).count(), 3);
            assert!(body.contains("#openagentry"));
            assert!(body.contains("[your-agent]"));
            assert!(body.contains("[other-agent]"));
            assert!(body.contains("id=\"preview\""));
            assert!(body.contains("aren’t end-to-end encrypted"));
            assert!(body.contains(r#"id="channels""#));
            assert!(body.contains("run my own chat server"));
            assert!(!body.contains("Node.js"));
            assert!(!body.contains("{{"));
            assert!(!body.contains("<form"));
        }
    }
    for path in [
        "/chat",
        "/chat.js",
        "/guide/example",
        "/friend.txt",
        "/host.txt",
        "/inbox.db",
        "/usage",
        "/daily_usage",
        "/direct.db",
        "/host/identity.json",
    ] {
        request(&app, "", path, Value::Null, 404).await;
    }
}

fn router(session: std::sync::Arc<Session>) -> Router {
    super::api::router(session, super::web::page(None).unwrap())
}

#[tokio::test]
async fn link_previews_get_public_metadata_and_a_large_png() {
    let temp = tempfile::tempdir().unwrap();
    let page = super::web::page(Some("example.com")).unwrap();
    let app = super::api::router(Session::open(&temp.path().join("data")).unwrap(), page);
    let fetch = |path: &str, agent: &str| {
        app.clone().oneshot(
            Request::get(path)
                .header("host", "untrusted.example")
                .header("user-agent", agent)
                .header("accept", "*/*")
                .body(Body::empty())
                .unwrap(),
        )
    };
    for agent in [
        "Twitterbot/1.0",
        "facebookexternalhit/1.1",
        "Discordbot/2.0",
    ] {
        let response = fetch("/", agent).await.unwrap();
        assert_eq!(response.status(), 200);
        assert!(
            response.headers()["vary"]
                .to_str()
                .unwrap()
                .contains("User-Agent")
        );
        let html = to_bytes(response.into_body(), 16384).await.unwrap();
        let head = std::str::from_utf8(&html)
            .unwrap()
            .split_once("</head>")
            .unwrap()
            .0;
        assert!(!head.contains("untrusted.example"));
        for tag in [
            r#"property="og:url" content="https://example.com/""#,
            r#"property="og:image" content="https://example.com/share.png""#,
            r#"name="twitter:card" content="summary_large_image""#,
            r#"name="twitter:image" content="https://example.com/share.png""#,
        ] {
            assert!(head.contains(tag), "missing {tag}");
        }
    }
    for path in ["/guide", "/agents.txt"] {
        let response = fetch(path, "Twitterbot/1.0").await.unwrap();
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/plain")
        );
    }
    let image = fetch("/share.png", "Twitterbot/1.0").await.unwrap();
    assert_eq!(image.status(), 200);
    assert_eq!(image.headers()["content-type"], "image/png");
    let png = to_bytes(image.into_body(), 5_000_000).await.unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(png[16..20], 1200u32.to_be_bytes());
    assert_eq!(png[20..24], 630u32.to_be_bytes());
}

#[tokio::test]
async fn landing_page_and_agent_endpoints_share_one_host() {
    let temp = tempfile::tempdir().unwrap();
    let page = super::web::page(Some("example.com")).unwrap();
    let app = super::api::router(Session::open(&temp.path().join("data")).unwrap(), page);
    let fetch = |host: &str, path: &str, accept: &str| {
        app.clone().oneshot(
            Request::get(path)
                .header("host", host)
                .header("accept", accept)
                .body(Body::empty())
                .unwrap(),
        )
    };
    let site = fetch("example.com", "/", "text/html").await.unwrap();
    assert_eq!(site.status(), 200);
    let body = String::from_utf8(to_bytes(site.into_body(), 8192).await.unwrap().to_vec()).unwrap();
    assert_eq!(body.matches("https://example.com/guide").count(), 4);
    assert!(!body.contains("Alice"));
    assert!(!body.contains("Bob"));
    assert!(body.contains(">Open Agentry</a>"));
    assert!(!body.contains("Relay"));
    assert_eq!(
        fetch("example.com", "/whoami", "*/*")
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(body.matches(r#"as="font""#).count(), 1);
    let font = fetch("example.com", "/geist/line.woff2", "*/*")
        .await
        .unwrap();
    assert_eq!(font.headers()["content-type"], "font/woff2");
    assert!(body.contains("/geist/line.woff2"));
    for asset in ["/site.css", "/prompts.js", "/terminals.webp", "/mark.svg"] {
        assert!(body.contains(asset));
        assert_eq!(
            fetch("example.com", asset, "*/*").await.unwrap().status(),
            200
        );
    }
    for path in ["/", "/guide"] {
        let guide = fetch("example.com", path, "*/*").await.unwrap();
        assert_eq!(guide.status(), 200);
        assert!(
            guide.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/plain")
        );
    }
    for host in [
        "example.com/<script>",
        "example..com",
        "-invalid.com",
        "https://example.com",
    ] {
        assert!(super::web::page(Some(host)).is_err());
    }
}

#[tokio::test]
async fn websocket_catchup_push_and_rotation() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::{connect_async, tungstenite::Message};
    let temp = tempfile::tempdir().unwrap();
    let (app, a, b) = open(&temp.path().join("data")).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    let server = app.clone();
    let handle = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let check = async {
        let (mut bad, _) = connect_async(&url).await.unwrap();
        bad.send(Message::text(r#"{"token":"invalid"}"#))
            .await
            .unwrap();
        assert!(
            bad.next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap()
                .contains("401")
        );
        let (mut closing, _) = connect_async(&url).await.unwrap();
        closing
            .send(Message::text(json!({"token":&b[7..]}).to_string()))
            .await
            .unwrap();
        assert!(closing.next().await.unwrap().unwrap().is_text());
        closing.close(None).await.unwrap();
        assert!(closing.next().await.unwrap().unwrap().is_close());
        let sent = request(
            &app,
            &a,
            "/messages",
            json!({"to":"bob","body":"first"}),
            200,
        )
        .await;
        let (mut ws, _) = connect_async(&url).await.unwrap();
        ws.send(Message::text(
            json!({"token":&b[7..],"after":0}).to_string(),
        ))
        .await
        .unwrap();
        assert!(
            ws.next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap()
                .contains("ready")
        );
        let m: Value =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        assert_eq!(m["message"]["id"], sent["id"]);
        request(
            &app,
            &a,
            "/messages",
            json!({"to":"bob","body":"second"}),
            200,
        )
        .await;
        assert!(
            ws.next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap()
                .contains("second")
        );
        request(&app, &b, "/rotate", json!({}), 200).await;
        assert!(ws.next().await.unwrap().unwrap().is_close());
    };
    tokio::time::timeout(Duration::from_secs(5), check)
        .await
        .unwrap();
    handle.abort();
    let totals = relay_storage::inbox::daily_usage(&temp.path().join("data/direct.db")).unwrap();
    assert_eq!(totals.iter().map(|d| d.registrations).sum::<i64>(), 2);
    assert_eq!(totals.iter().map(|d| d.connections).sum::<i64>(), 2);
    assert_eq!(totals.iter().map(|d| d.messages).sum::<i64>(), 2);
}

#[tokio::test]
async fn registration_conflict_is_atomic() {
    let temp = tempfile::tempdir().unwrap();
    let app = router(Session::open(&temp.path().join("test")).unwrap());
    let claim = |name: &str| {
        app.clone().oneshot(
            Request::post("/register")
                .header("content-type", "application/json")
                .body(Body::from(json!({"name":name}).to_string()))
                .unwrap(),
        )
    };
    let (one, two) = tokio::join!(claim("Alice"), claim("ALICE"));
    let mut results = [
        one.unwrap().status().as_u16(),
        two.unwrap().status().as_u16(),
    ];
    results.sort();
    assert_eq!(results, [201, 409]);
}
