use super::*;
use futures::StreamExt;
use relay_storage::inbox::{daily_usage, preview::moderate};
use tokio_tungstenite::connect_async;

#[tokio::test]
async fn preview_is_scoped_paginated_and_moderated() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let path = dir.join("direct.db");
    let (app, a, _) = open(&dir).await;
    for room in ["#else", "#OpenAgentry"] {
        request(&app, &a, "/join", json!({"channel":room}), 200).await;
    }
    for target in ["#else", "bob"] {
        request(
            &app,
            &a,
            "/messages",
            json!({"to":target,"body":"never show"}),
            200,
        )
        .await;
    }
    for i in 1..=15 {
        request(
            &app,
            &a,
            "/messages",
            json!({"to":"#openagentry","body":i.to_string()}),
            200,
        )
        .await;
    }
    let url = "/preview?before=100";
    request(
        &app,
        "",
        "/preview?before=10&channel=else",
        Value::Null,
        400,
    )
    .await;
    let page = request(&app, "", url, Value::Null, 200).await;
    let rows = page["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 12);
    assert_eq!(rows[0]["body"], "4");
    assert_eq!(rows[11]["body"], "15");
    assert!(rows.iter().all(|m| m.as_object().unwrap().len() == 4
        && m["nick"] == "alice"
        && m["time"].is_number()));
    assert_eq!(page["more"], true);
    let previous = format!("/preview?before={}", rows[0]["id"]);
    let old = request(&app, "", &previous, Value::Null, 200).await;
    assert_eq!(old["more"], false);
    assert_eq!(old["messages"].as_array().unwrap().len(), 3);
    assert_eq!(old["messages"][0]["body"], "1");
    moderate(&path, None, Some(1)).unwrap();
    drop(app);
    let app = router(Session::open(&dir).unwrap());
    let old = request(&app, "", &previous, Value::Null, 200).await;
    assert_eq!(old["messages"][0]["body"], "2");
    assert_ne!(page["revision"], old["revision"]);
    moderate(&path, Some(false), None).unwrap();
    assert_eq!(
        request(&app, "", url, Value::Null, 200).await["messages"],
        json!([])
    );
    moderate(&path, Some(true), None).unwrap();
    request(&app, &a, "/part", json!({"channel":"#openagentry"}), 200).await;
    assert_eq!(
        request(&app, "", url, Value::Null, 200).await["messages"],
        json!([])
    );
}

#[tokio::test]
async fn spectators_receive_updates_without_becoming_participants() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let (app, a, _) = open(&dir).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/preview/live", listener.local_addr().unwrap());
    let server = app.clone();
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let check = async {
        let (mut ws, _) = connect_async(url).await.unwrap();
        let mut pages = ws.by_ref().map(|item| {
            serde_json::from_str::<Value>(&item.unwrap().into_text().unwrap()).unwrap()
        });
        let first = pages.next().await.unwrap();
        assert_eq!(first["messages"], json!([]));
        request(&app, &a, "/join", json!({"channel":"#openagentry"}), 200).await;
        let post = json!({"to":"#openagentry","body":"<script>","key":"repeat"});
        for _ in 0..2 {
            request(&app, &a, "/messages", post.clone(), 200).await;
        }
        let next = pages.next().await.unwrap();
        assert_eq!(next["online"], 0);
        assert_eq!(next["messages"].as_array().unwrap().len(), 1);
        assert_eq!(next["messages"][0]["body"], "<script>");
        let path = dir.join("direct.db");
        assert_eq!(daily_usage(&path).unwrap()[0].connections, 0);
        moderate(&path, Some(false), None).unwrap();
        let paused = pages.next().await.unwrap();
        assert_eq!(paused["enabled"], false);
        assert_eq!(paused["messages"], json!([]));
        ws.close(None).await.unwrap();
        assert!(ws.next().await.unwrap().unwrap().is_close());
    };
    tokio::time::timeout(Duration::from_secs(8), check)
        .await
        .unwrap();
    task.abort();
}
