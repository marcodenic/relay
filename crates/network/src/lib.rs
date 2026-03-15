mod event_loop;
pub mod message;

use std::io;
use std::time::Duration;

use libp2p::{
    Multiaddr, PeerId, autonat, dcutr, gossipsub, identify, mdns, noise, relay, rendezvous, tcp,
    yamux,
};
use relay_core_model::{NetworkStatus, RoomMessage, SendOutcome};
use relay_crypto::Identity;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{info, warn};

pub use message::short_hex;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct NetworkConfig {
    pub nickname: String,
    pub listen_port: u16,
    pub room_topic: String,
    pub dial_addresses: Vec<String>,
    /// Path to the identity key file. If `None`, a fresh ephemeral identity is
    /// generated (not persisted).
    pub identity_path: Option<std::path::PathBuf>,
    /// Rendezvous server multiaddresses to register with and discover peers from.
    pub rendezvous_addresses: Vec<String>,
    /// Namespace to register under on the rendezvous server.
    pub rendezvous_namespace: String,
    /// Whether rendezvous discovery is enabled.
    pub rendezvous_enabled: bool,
    /// Relay server multiaddresses to reserve a circuit on.
    pub relay_addresses: Vec<String>,
    /// Whether relay support is enabled.
    pub relay_enabled: bool,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            nickname: "guest".to_owned(),
            listen_port: 0,
            room_topic: "#global".to_owned(),
            dial_addresses: Vec::new(),
            identity_path: None,
            rendezvous_addresses: Vec::new(),
            rendezvous_namespace: "relay-global".to_owned(),
            rendezvous_enabled: false,
            relay_addresses: Vec::new(),
            relay_enabled: false,
        }
    }
}

pub struct NetworkHandle {
    pub status_rx: watch::Receiver<NetworkStatus>,
    pub log_rx: mpsc::Receiver<relay_core_model::NetworkEvent>,
    /// Send a message string; the network layer wraps it in a signed ChatEvent.
    pub sender: NetworkSender,
    pub message_rx: mpsc::Receiver<RoomMessage>,
    /// Verified `ChatEvent`s (both sent and received) for persistence.
    pub event_rx: mpsc::Receiver<relay_core_model::ChatEvent>,
    /// The public key bytes of the local identity.
    pub pubkey: Vec<u8>,
    /// The libp2p PeerId derived from the persisted identity.
    pub local_peer_id: String,
}

#[derive(Debug, Clone)]
pub struct NetworkSender {
    msg_tx: mpsc::Sender<OutboundMessage>,
    cmd_tx: mpsc::Sender<NetworkCommand>,
}

impl NetworkSender {
    pub async fn queue_message(&self, room_id: &str, text: String) -> anyhow::Result<()> {
        self.msg_tx
            .send(OutboundMessage {
                room_id: room_id.to_owned(),
                text,
                result_tx: None,
            })
            .await
            .map_err(|_| anyhow::anyhow!("outbound message channel closed"))
    }

    pub async fn send_message(&self, room_id: &str, text: String) -> anyhow::Result<SendOutcome> {
        let (result_tx, result_rx) = oneshot::channel();
        self.msg_tx
            .send(OutboundMessage {
                room_id: room_id.to_owned(),
                text,
                result_tx: Some(result_tx),
            })
            .await
            .map_err(|_| anyhow::anyhow!("outbound message channel closed"))?;

        result_rx
            .await
            .map_err(|_| anyhow::anyhow!("outbound message result channel closed"))
    }

    pub async fn join_room(&self, room_id: String) -> anyhow::Result<()> {
        let (result_tx, result_rx) = oneshot::channel();
        self.cmd_tx
            .send(NetworkCommand::JoinRoom { room_id, result_tx })
            .await
            .map_err(|_| anyhow::anyhow!("command channel closed"))?;
        result_rx
            .await
            .map_err(|_| anyhow::anyhow!("join result channel closed"))?
            .map_err(|e| anyhow::anyhow!("subscribe failed: {e}"))
    }

    pub async fn leave_room(&self, room_id: String) -> anyhow::Result<()> {
        let (result_tx, result_rx) = oneshot::channel();
        self.cmd_tx
            .send(NetworkCommand::LeaveRoom { room_id, result_tx })
            .await
            .map_err(|_| anyhow::anyhow!("command channel closed"))?;
        result_rx
            .await
            .map_err(|_| anyhow::anyhow!("leave result channel closed"))?
            .map_err(|e| anyhow::anyhow!("unsubscribe failed: {e}"))
    }
}

// ---------------------------------------------------------------------------
// Internal types
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub(crate) struct OutboundMessage {
    pub room_id: String,
    pub text: String,
    pub result_tx: Option<oneshot::Sender<SendOutcome>>,
}

#[derive(Debug)]
pub(crate) enum NetworkCommand {
    JoinRoom {
        room_id: String,
        result_tx: oneshot::Sender<Result<(), String>>,
    },
    LeaveRoom {
        room_id: String,
        result_tx: oneshot::Sender<Result<(), String>>,
    },
}

// ---------------------------------------------------------------------------
// Combined libp2p behaviour
// ---------------------------------------------------------------------------

#[derive(libp2p::swarm::NetworkBehaviour)]
pub(crate) struct NodeBehaviour {
    pub gossipsub: gossipsub::Behaviour,
    pub mdns: mdns::tokio::Behaviour,
    pub identify: identify::Behaviour,
    pub rendezvous: rendezvous::client::Behaviour,
    pub relay_client: relay::client::Behaviour,
    pub dcutr: dcutr::Behaviour,
    pub autonat: autonat::v1::Behaviour,
}

// ---------------------------------------------------------------------------
// Spawn the real libp2p node
// ---------------------------------------------------------------------------

pub fn spawn_node(config: NetworkConfig) -> anyhow::Result<NetworkHandle> {
    let identity = match &config.identity_path {
        Some(path) => Identity::load_or_create(path)?,
        None => Identity::generate(),
    };
    let pubkey = identity.pubkey_bytes();

    // Derive the libp2p transport identity from the same Ed25519 key material
    // so that PeerId is stable across restarts when using --data-dir.
    let mut secret = identity.secret_key_bytes();
    let keypair = libp2p::identity::Keypair::ed25519_from_bytes(&mut secret)
        .map_err(|e| anyhow::anyhow!("failed to derive libp2p keypair: {e}"))?;

    let mut swarm = libp2p::SwarmBuilder::with_existing_identity(keypair)
        .with_tokio()
        .with_tcp(
            tcp::Config::default(),
            noise::Config::new,
            yamux::Config::default,
        )?
        .with_relay_client(noise::Config::new, yamux::Config::default)?
        .with_behaviour(|key, relay_client| {
            let gs_config = gossipsub::ConfigBuilder::default()
                .heartbeat_interval(Duration::from_secs(1))
                .build()
                .map_err(|msg| io::Error::new(io::ErrorKind::Other, msg))?;

            let gossipsub_behaviour = gossipsub::Behaviour::new(
                gossipsub::MessageAuthenticity::Signed(key.clone()),
                gs_config,
            )
            .map_err(|msg| io::Error::new(io::ErrorKind::Other, msg))?;

            let mdns_behaviour =
                mdns::tokio::Behaviour::new(mdns::Config::default(), key.public().to_peer_id())?;

            let identify_behaviour = identify::Behaviour::new(identify::Config::new(
                "/relay/id/1.0.0".to_owned(),
                key.public(),
            ));

            let rendezvous_behaviour = rendezvous::client::Behaviour::new(key.clone());

            let local_peer_id = key.public().to_peer_id();
            let dcutr_behaviour = dcutr::Behaviour::new(local_peer_id);

            let autonat_behaviour = autonat::v1::Behaviour::new(
                local_peer_id,
                autonat::v1::Config {
                    boot_delay: Duration::from_secs(10),
                    refresh_interval: Duration::from_secs(60),
                    retry_interval: Duration::from_secs(30),
                    ..Default::default()
                },
            );

            Ok(NodeBehaviour {
                gossipsub: gossipsub_behaviour,
                mdns: mdns_behaviour,
                identify: identify_behaviour,
                rendezvous: rendezvous_behaviour,
                relay_client,
                dcutr: dcutr_behaviour,
                autonat: autonat_behaviour,
            })
        })?
        .with_swarm_config(|cfg| cfg.with_idle_connection_timeout(Duration::from_secs(120)))
        .build();

    let local_peer_id = *swarm.local_peer_id();
    info!(%local_peer_id, "local peer id");

    let listen_addr: Multiaddr = format!("/ip4/0.0.0.0/tcp/{}", config.listen_port).parse()?;
    swarm.listen_on(listen_addr)?;

    let topic = gossipsub::IdentTopic::new(&config.room_topic);
    swarm
        .behaviour_mut()
        .gossipsub
        .subscribe(&topic)
        .map_err(|e| anyhow::anyhow!("gossipsub subscribe: {e}"))?;

    for addr_str in &config.dial_addresses {
        match addr_str.parse::<Multiaddr>() {
            Ok(addr) => {
                if let Err(e) = swarm.dial(addr) {
                    warn!(addr = %addr_str, %e, "initial dial failed");
                }
            }
            Err(e) => warn!(addr = %addr_str, %e, "invalid multiaddr"),
        }
    }

    // Parse rendezvous server addresses and extract PeerIds for the event loop.
    let mut rendezvous_peers: Vec<(PeerId, Multiaddr)> = Vec::new();
    if config.rendezvous_enabled {
        for addr_str in &config.rendezvous_addresses {
            match addr_str.parse::<Multiaddr>() {
                Ok(addr) => {
                    // Extract PeerId from the multiaddr (last /p2p/<peer_id> component).
                    let maybe_peer_id = addr.iter().find_map(|proto| {
                        if let libp2p::multiaddr::Protocol::P2p(peer_id) = proto {
                            Some(peer_id)
                        } else {
                            None
                        }
                    });
                    match maybe_peer_id {
                        Some(peer_id) => {
                            if let Err(e) = swarm.dial(addr.clone()) {
                                warn!(addr = %addr_str, %e, "rendezvous server dial failed");
                            }
                            rendezvous_peers.push((peer_id, addr));
                        }
                        None => {
                            warn!(addr = %addr_str, "rendezvous address must contain /p2p/<peer_id>");
                        }
                    }
                }
                Err(e) => warn!(addr = %addr_str, %e, "invalid rendezvous multiaddr"),
            }
        }
    }

    // Validate the rendezvous namespace early so an invalid value surfaces
    // as a startup error instead of a runtime panic.
    let rendezvous_ns = if config.rendezvous_enabled {
        Some(
            rendezvous::Namespace::new(config.rendezvous_namespace.clone())
                .map_err(|_| anyhow::anyhow!("rendezvous namespace is too long"))?,
        )
    } else {
        None
    };

    // Parse relay server addresses and listen on their /p2p-circuit addresses.
    let mut relay_peers: Vec<(PeerId, Multiaddr)> = Vec::new();
    if config.relay_enabled {
        for addr_str in &config.relay_addresses {
            match addr_str.parse::<Multiaddr>() {
                Ok(addr) => {
                    let maybe_peer_id = addr.iter().find_map(|proto| {
                        if let libp2p::multiaddr::Protocol::P2p(peer_id) = proto {
                            Some(peer_id)
                        } else {
                            None
                        }
                    });
                    match maybe_peer_id {
                        Some(peer_id) => {
                            // Dial the relay server.
                            if let Err(e) = swarm.dial(addr.clone()) {
                                warn!(addr = %addr_str, %e, "relay server dial failed");
                            }
                            // Listen on the relay circuit address for inbound
                            // relayed connections.
                            let circuit_addr =
                                addr.clone().with(libp2p::multiaddr::Protocol::P2pCircuit);
                            if let Err(e) = swarm.listen_on(circuit_addr) {
                                warn!(addr = %addr_str, %e, "relay circuit listen failed");
                            }
                            relay_peers.push((peer_id, addr));
                        }
                        None => {
                            warn!(addr = %addr_str, "relay address must contain /p2p/<peer_id>");
                        }
                    }
                }
                Err(e) => warn!(addr = %addr_str, %e, "invalid relay multiaddr"),
            }
        }
    }

    let (status_tx, status_rx) = watch::channel(NetworkStatus::default());
    let (log_tx, log_rx) = mpsc::channel(256);
    let (msg_out_tx, msg_out_rx) = mpsc::channel::<OutboundMessage>(64);
    let (msg_in_tx, msg_in_rx) = mpsc::channel(256);
    let (event_out_tx, event_out_rx) = mpsc::channel::<relay_core_model::ChatEvent>(256);
    let (cmd_tx, cmd_rx) = mpsc::channel::<NetworkCommand>(64);

    tokio::spawn(event_loop::run_event_loop(
        swarm,
        config,
        identity,
        topic,
        status_tx,
        log_tx,
        msg_out_rx,
        msg_in_tx,
        event_out_tx,
        cmd_rx,
        rendezvous_peers,
        rendezvous_ns,
        relay_peers,
    ));

    Ok(NetworkHandle {
        status_rx,
        log_rx,
        sender: NetworkSender {
            msg_tx: msg_out_tx,
            cmd_tx,
        },
        message_rx: msg_in_rx,
        event_rx: event_out_rx,
        pubkey,
        local_peer_id: local_peer_id.to_string(),
    })
}

#[cfg(test)]
mod tests {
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
}
