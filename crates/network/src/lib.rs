mod event_loop;
mod message;
mod rooms;

use std::collections::HashMap;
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

#[derive(Default)]
struct Servers {
    rendezvous: HashMap<PeerId, Multiaddr>,
    namespace: Option<rendezvous::Namespace>,
    relays: HashMap<PeerId, Multiaddr>,
}

fn dial_servers(
    swarm: &mut libp2p::Swarm<NodeBehaviour>,
    addresses: &[String],
    listen_on_circuit: bool,
) -> HashMap<PeerId, Multiaddr> {
    let mut peers = HashMap::new();
    for address in addresses {
        let Ok(addr) = address.parse::<Multiaddr>() else {
            warn!(%address, "invalid server multiaddr");
            continue;
        };
        let Some(peer) = addr.iter().find_map(|part| match part {
            libp2p::multiaddr::Protocol::P2p(peer) => Some(peer),
            _ => None,
        }) else {
            warn!(%address, "server address must contain /p2p/<peer_id>");
            continue;
        };
        if let Err(e) = swarm.dial(addr.clone()) {
            warn!(%address, %e, "server dial failed");
        }
        if listen_on_circuit {
            let circuit = addr.clone().with(libp2p::multiaddr::Protocol::P2pCircuit);
            if let Err(e) = swarm.listen_on(circuit) {
                warn!(%address, %e, "relay circuit listen failed");
            }
        }
        peers.insert(peer, addr);
    }
    peers
}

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
                .map_err(io::Error::other)?;

            let gossipsub_behaviour = gossipsub::Behaviour::new(
                gossipsub::MessageAuthenticity::Signed(key.clone()),
                gs_config,
            )
            .map_err(io::Error::other)?;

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

    let mut servers = Servers::default();
    if config.rendezvous_enabled {
        servers.namespace = Some(
            rendezvous::Namespace::new(config.rendezvous_namespace.clone())
                .map_err(|_| anyhow::anyhow!("rendezvous namespace is too long"))?,
        );
        servers.rendezvous = dial_servers(&mut swarm, &config.rendezvous_addresses, false);
    }
    if config.relay_enabled {
        servers.relays = dial_servers(&mut swarm, &config.relay_addresses, true);
    }

    let (status_tx, status_rx) = watch::channel(NetworkStatus::default());
    let (log_tx, log_rx) = mpsc::channel(256);
    let (msg_out_tx, msg_out_rx) = mpsc::channel::<OutboundMessage>(64);
    let (msg_in_tx, msg_in_rx) = mpsc::channel(256);
    let (event_out_tx, event_out_rx) = mpsc::channel::<relay_core_model::ChatEvent>(256);
    let (cmd_tx, cmd_rx) = mpsc::channel::<NetworkCommand>(64);

    let channels = event_loop::Channels {
        status_tx,
        log_tx,
        msg_out_rx,
        msg_in_tx,
        event_out_tx,
        cmd_rx,
    };
    tokio::spawn(event_loop::run_event_loop(
        swarm, config, identity, topic, channels, servers,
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
mod tests;
