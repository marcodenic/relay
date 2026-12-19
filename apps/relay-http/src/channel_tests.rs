use super::*;

#[tokio::test]
async fn channel_access_and_history_follow_membership() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let (app, a, b) = open(&dir).await;
    let room = json!({"channel":"#Chat"});
    let msg = json!({"to":"#chat","body":"hello","key":"first"});
    request(&app, "", "/join", room.clone(), 401).await;
    request(&app, &a, "/join", json!({"channel":"no hash"}), 400).await;
    request(&app, &a, "/messages", msg.clone(), 403).await;
    request(&app, &a, "/join", room.clone(), 200).await;
    request(&app, &b, "/names?channel=%23chat", Value::Null, 403).await;
    let first = request(&app, &a, "/messages", msg.clone(), 200).await;
    request(&app, &b, "/join", room.clone(), 200).await;
    assert_eq!(
        request(&app, &b, "/messages", Value::Null, 200).await["messages"],
        json!([])
    );
    request(
        &app,
        &b,
        "/messages",
        json!({"to":"#chat","body":"hidden","reply_to":first["id"]}),
        400,
    )
    .await;
    request(&app, &b, "/nick", json!({"name":"ALICE"}), 409).await;
    request(&app, &b, "/nick", json!({"name":"Sam"}), 200).await;
    let sent = request(
        &app,
        &a,
        "/messages",
        json!({"to":"#Chat","body":"hey","key":"next"}),
        200,
    )
    .await;
    assert_eq!(request(&app, &a, "/messages", msg, 200).await, first);
    request(&app, &a, "/join", json!({"channel":"#else"}), 200).await;
    request(
        &app,
        &a,
        "/messages",
        json!({"to":"#else","body":"hello","key":"first"}),
        409,
    )
    .await;
    drop(app);
    let app = router(Session::open(&dir).unwrap());
    let names = request(&app, &a, "/names?channel=%23CHAT", Value::Null, 200).await;
    assert_eq!(names["names"], json!(["Sam", "alice"]));
    request(&app, &b, "/join", room.clone(), 200).await;
    let page = request(&app, &b, "/messages", Value::Null, 200).await;
    assert_eq!(page["messages"].as_array().unwrap().len(), 1);
    assert_eq!(page["messages"][0]["channel"], "#chat");
    request(
        &app,
        &b,
        "/messages",
        json!({"to":"#Chat","body":"reply","reply_to":sent["id"]}),
        200,
    )
    .await;
    let replies = request(&app, &a, "/messages", Value::Null, 200).await;
    assert_eq!(replies["messages"][0]["from"], "Sam");
    request(&app, &b, "/part", room.clone(), 200).await;
    assert_eq!(
        request(&app, &b, "/messages", Value::Null, 200).await["messages"],
        json!([])
    );
    request(&app, &a, "/part", room, 200).await;
    assert_eq!(
        request(&app, &a, "/channels", Value::Null, 200).await["channels"],
        json!([{"name":"#else","members":1,"joined":true}])
    );
}

#[tokio::test]
async fn public_stats_count_unique_listeners_and_only_their_channels() {
    use crate::{api::subscribe, session::digest};

    let tmp = tempfile::tempdir().unwrap();
    let session = Session::open(&tmp.path().join("stats")).unwrap();
    let app = router(session.clone());
    let a = participant(&app, "alpha").await;
    let b = participant(&app, "bravo").await;
    for (who, name) in [
        (&a, "#Music"),
        (&a, "#chess"),
        (&b, "#music"),
        (&b, "#empty"),
    ] {
        request(&app, who, "/join", json!({"channel":name}), 200).await;
    }
    let key = digest(a.strip_prefix("Bearer ").unwrap());
    let first = subscribe(&session, key).await.unwrap();
    let second = subscribe(&session, key).await.unwrap();
    assert_eq!(
        request(&app, "", "/stats", Value::Null, 200).await,
        json!({"online":1,"channels":["#chess","#music"]})
    );
    drop((first, second));
    session.stats.lock().await.take();
    assert_eq!(
        request(&app, "", "/stats", Value::Null, 200).await,
        json!({"online":0,"channels":[]})
    );
}

#[tokio::test]
async fn presence_is_automatic_live_and_channel_scoped() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::{connect_async, tungstenite::Message};
    let tmp = tempfile::tempdir().unwrap();
    let (app, a, b) = open(&tmp.path().join("data")).await;
    let room = json!({"channel":"#chat"});
    request(&app, &a, "/join", room.clone(), 200).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    let server = app.clone();
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let check = async {
        let (mut socket, _) = connect_async(&url).await.unwrap();
        socket
            .send(Message::text(json!({"token":&a[7..]}).to_string()))
            .await
            .unwrap();
        let mut frames = socket.map(|item| {
            serde_json::from_str::<Value>(&item.unwrap().into_text().unwrap()).unwrap()
        });
        assert_eq!(frames.next().await.unwrap()["type"], "ready");
        request(&app, &b, "/join", json!({"channel":"#unrelated"}), 200).await;
        request(&app, &b, "/join", room.clone(), 200).await;
        request(&app, &b, "/join", room.clone(), 200).await;
        request(&app, &b, "/nick", json!({"name":"sam"}), 200).await;
        request(&app, &b, "/part", room.clone(), 200).await;
        request(&app, &b, "/part", room.clone(), 200).await;
        request(&app, &b, "/join", room, 200).await;
        let delete = Request::delete("/session")
            .header("authorization", &b)
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.clone().oneshot(delete).await.unwrap().status(), 204);
        for (kind, name) in [
            ("join", "bob"),
            ("nick", "bob"),
            ("part", "sam"),
            ("join", "sam"),
            ("quit", "sam"),
        ] {
            let event = frames.next().await.unwrap();
            assert_eq!(event["type"], kind);
            assert_eq!(event["name"], name);
            assert_eq!(event["channel"], "#chat");
            if kind == "nick" {
                assert_eq!(event["new_name"], "sam");
            }
        }
        assert_eq!(
            request(&app, &a, "/messages", Value::Null, 200).await["messages"],
            json!([])
        );
    };
    tokio::time::timeout(Duration::from_secs(5), check)
        .await
        .unwrap();
    task.abort();
}
