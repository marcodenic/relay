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
