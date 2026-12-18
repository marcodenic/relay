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
        identity_path: None,
        ..Default::default()
    })
    .unwrap();

    let mut node_b = spawn_node(NetworkConfig {
        nickname: "bob".to_owned(),
        listen_port: port_b,
        room_topic: "#global".to_owned(),
        dial_addresses: vec![format!("/ip4/127.0.0.1/tcp/{port_a}")],
        identity_path: None,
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
        identity_path: None,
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

#[test]
fn default_network_config_has_rendezvous_disabled() {
    let config = NetworkConfig::default();
    assert!(!config.rendezvous_enabled);
    assert!(config.rendezvous_addresses.is_empty());
    assert_eq!(config.rendezvous_namespace, "relay-global");
}

#[tokio::test]
async fn spawn_node_with_rendezvous_disabled_succeeds() {
    // Even with rendezvous fields present but disabled, spawn should work.
    let _handle = spawn_node(NetworkConfig {
        nickname: "test".to_owned(),
        listen_port: free_port(),
        rendezvous_enabled: false,
        rendezvous_addresses: vec![],
        ..Default::default()
    })
    .unwrap();
}

#[tokio::test]
async fn spawn_node_ignores_rendezvous_addr_without_peer_id_when_enabled() {
    // An address missing /p2p/<peer_id> should be warned but not panic.
    let _handle = spawn_node(NetworkConfig {
        nickname: "test".to_owned(),
        listen_port: free_port(),
        rendezvous_enabled: true,
        rendezvous_addresses: vec!["/ip4/1.2.3.4/tcp/62649".to_owned()],
        ..Default::default()
    })
    .unwrap();
}

#[tokio::test]
async fn custom_rendezvous_namespace_is_accepted() {
    // Verify Namespace::new works for the same values our config will pass.
    let ns = rendezvous::Namespace::new("my-custom-ns".to_owned());
    assert!(ns.is_ok(), "custom namespace must be accepted");
    assert_eq!(ns.unwrap().to_string(), "my-custom-ns");
}

#[tokio::test]
async fn status_reports_empty_rendezvous_nodes_on_start() {
    let handle = spawn_node(NetworkConfig {
        nickname: "test".to_owned(),
        listen_port: free_port(),
        rendezvous_enabled: true,
        rendezvous_namespace: "custom-ns".to_owned(),
        rendezvous_addresses: vec![],
        ..Default::default()
    })
    .unwrap();
    let status = handle.status_rx.borrow().clone();
    assert!(
        status.rendezvous_nodes.is_empty(),
        "no servers configured, so rendezvous_nodes must be empty",
    );
}

#[tokio::test]
async fn spawn_node_rejects_too_long_rendezvous_namespace() {
    // Namespace has a 255-byte limit in the rendezvous spec.
    let long_ns = "a".repeat(300);
    let result = spawn_node(NetworkConfig {
        nickname: "test".to_owned(),
        listen_port: free_port(),
        rendezvous_enabled: true,
        rendezvous_namespace: long_ns,
        rendezvous_addresses: vec![],
        ..Default::default()
    });
    assert!(
        result.is_err(),
        "too-long namespace must be rejected at startup"
    );
    let err = format!("{}", result.err().unwrap());
    assert!(
        err.contains("namespace"),
        "error should mention namespace: {err}",
    );
}

#[test]
fn default_network_config_has_relay_disabled() {
    let config = NetworkConfig::default();
    assert!(!config.relay_enabled);
    assert!(config.relay_addresses.is_empty());
}

#[tokio::test]
async fn spawn_node_with_relay_disabled_succeeds() {
    let _handle = spawn_node(NetworkConfig {
        nickname: "test".to_owned(),
        listen_port: free_port(),
        relay_enabled: false,
        relay_addresses: vec![],
        ..Default::default()
    })
    .unwrap();
}

#[tokio::test]
async fn spawn_node_with_relay_enabled_no_addresses_succeeds() {
    // Relay enabled but no servers configured — should work fine.
    let _handle = spawn_node(NetworkConfig {
        nickname: "test".to_owned(),
        listen_port: free_port(),
        relay_enabled: true,
        relay_addresses: vec![],
        ..Default::default()
    })
    .unwrap();
}

#[tokio::test]
async fn status_reports_empty_relay_nodes_on_start() {
    let handle = spawn_node(NetworkConfig {
        nickname: "test".to_owned(),
        listen_port: free_port(),
        relay_enabled: true,
        relay_addresses: vec![],
        ..Default::default()
    })
    .unwrap();
    let status = handle.status_rx.borrow().clone();
    assert!(
        status.relay_nodes.is_empty(),
        "no relay servers configured, so relay_nodes must be empty",
    );
    assert_eq!(status.nat_status, "unknown");
}
