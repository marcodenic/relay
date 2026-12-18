use super::*;
use relay_core_model::{NetworkEvent, NetworkEventDetail, SendOutcome};
use relay_crypto::Identity;
use std::net::TcpListener;
use tokio::time::{Duration, timeout};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_peers_exchange_messages_over_local_tcp() {
    let port_a = free_port();
    let port_b = free_port();

    let mut node_a = spawn_node(NetworkConfig {
        nickname: "alice".to_owned(),
        listen_port: port_a,
        room_topic: "#global".to_owned(),
        dial_addresses: Vec::new(),
        ..Default::default()
    })
    .unwrap();

    let mut node_b = spawn_node(NetworkConfig {
        nickname: "bob".to_owned(),
        listen_port: port_b,
        room_topic: "#global".to_owned(),
        dial_addresses: vec![format!("/ip4/127.0.0.1/tcp/{port_a}")],
        ..Default::default()
    })
    .unwrap();

    wait_for_connection(&mut node_a.status_rx).await;
    wait_for_connection(&mut node_b.status_rx).await;
    wait_for_subscription(&mut node_a.log_rx).await;

    // Allow gossipsub mesh to form (at least 2 heartbeat intervals).
    tokio::time::sleep(Duration::from_secs(2)).await;

    let send_result = node_b
        .sender
        .send_message("#global", "hello from bob".to_owned())
        .await
        .unwrap();
    assert!(matches!(send_result, SendOutcome::Published { .. }));

    let message = timeout(Duration::from_secs(10), node_a.message_rx.recv())
        .await
        .expect("timed out waiting for room message")
        .expect("message channel closed");

    assert_eq!(message.content, "hello from bob");
    assert_eq!(message.nickname, "bob");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_publish_does_not_emit_event_for_persistence() {
    let port = free_port();
    let mut node = spawn_node(NetworkConfig {
        nickname: "solo".to_owned(),
        listen_port: port,
        room_topic: "#global".to_owned(),
        dial_addresses: Vec::new(),
        ..Default::default()
    })
    .unwrap();

    let send_result = node
        .sender
        .send_message("#global", "nobody is here".to_owned())
        .await
        .unwrap();

    match send_result {
        SendOutcome::Failed { room_id, reason } => {
            assert_eq!(room_id, "#global");
            assert!(
                reason.contains("InsufficientPeers"),
                "unexpected failure reason: {reason}"
            );
        }
        other => panic!("expected failed publish, got {other:?}"),
    }

    assert!(
        timeout(Duration::from_millis(250), node.event_rx.recv())
            .await
            .is_err(),
        "failed publish should not emit an event for persistence"
    );
}

async fn wait_for_connection(status_rx: &mut watch::Receiver<NetworkStatus>) {
    if status_rx.borrow().connected_peers > 0 {
        return;
    }

    timeout(Duration::from_secs(10), async {
        loop {
            status_rx.changed().await.expect("status channel closed");
            if status_rx.borrow().connected_peers > 0 {
                break;
            }
        }
    })
    .await
    .expect("timed out waiting for peer connection");
}

async fn wait_for_subscription(log_rx: &mut mpsc::Receiver<NetworkEvent>) {
    timeout(Duration::from_secs(10), async {
        while let Some(event) = log_rx.recv().await {
            if let NetworkEventDetail::RoomSubscriptionChanged {
                room_id,
                subscribed: true,
            } = event.detail
            {
                if room_id == "#global" {
                    return;
                }
            }
        }
        panic!("log channel closed before subscription event");
    })
    .await
    .expect("timed out waiting for subscription event");
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind free port")
        .local_addr()
        .expect("read local addr")
        .port()
}

#[test]
fn persisted_identity_yields_stable_peer_id() {
    let dir = std::env::temp_dir().join(format!("relay-test-peerid-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("identity.json");

    let id1 = Identity::load_or_create(&path).unwrap();
    let pubkey1 = id1.pubkey_bytes();
    let mut secret1 = id1.secret_key_bytes();
    let kp1 = libp2p::identity::Keypair::ed25519_from_bytes(&mut secret1).unwrap();
    let pid1 = kp1.public().to_peer_id();

    let id2 = Identity::load_or_create(&path).unwrap();
    let pubkey2 = id2.pubkey_bytes();
    let mut secret2 = id2.secret_key_bytes();
    let kp2 = libp2p::identity::Keypair::ed25519_from_bytes(&mut secret2).unwrap();
    let pid2 = kp2.public().to_peer_id();

    assert_eq!(pid1, pid2, "PeerId must be stable across reloads");
    assert_eq!(pubkey1, pubkey2, "pubkey must be stable across reloads");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn standalone_peers_need_no_servers() {
    let config = NetworkConfig::default();
    assert_eq!(config.rendezvous_namespace, "relay-global");
    assert!(config.relay_addresses.is_empty() && config.rendezvous_addresses.is_empty());
    let peer = spawn_node(config).unwrap();
    let status = peer.status_rx.borrow();
    assert!(status.rendezvous_nodes.is_empty() && status.relay_nodes.is_empty());
    assert!(!status.relay_enabled);
    assert_eq!(status.nat_status, "unknown");
}

#[tokio::test]
async fn invalid_peer_addresses_do_not_prevent_startup() {
    let addr = vec!["/ip4/127.0.0.1/tcp/62649".to_owned()]; // no peer ID
    spawn_node(NetworkConfig {
        rendezvous_addresses: addr.clone(),
        rendezvous_namespace: "custom-ns".to_owned(),
        relay_addresses: addr,
        ..Default::default()
    })
    .unwrap();
}

#[tokio::test]
async fn reject_oversized_rendezvous_namespace() {
    let result = spawn_node(NetworkConfig {
        rendezvous_namespace: "a".repeat(300),
        rendezvous_addresses: vec!["/ip4/127.0.0.1/tcp/62649".to_owned()],
        ..Default::default()
    });
    assert!(result.err().unwrap().to_string().contains("namespace"));
}
