use std::collections::HashSet;
use std::io;
use std::time::Duration;

use futures::StreamExt;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId, gossipsub, mdns, noise, tcp, yamux};
use relay_core_model::{
    ConnectionMode, NetworkEvent, NetworkEventDetail, NetworkStatus, RoomMessage,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct NetworkConfig {
    pub nickname: String,
    pub listen_port: u16,
    pub room_topic: String,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            nickname: "guest".to_owned(),
            listen_port: 0,
            room_topic: "chat/global/v1".to_owned(),
        }
    }
}

pub struct NetworkHandle {
    pub status_rx: watch::Receiver<NetworkStatus>,
    pub log_rx: mpsc::Receiver<NetworkEvent>,
    pub message_tx: mpsc::Sender<String>,
    pub message_rx: mpsc::Receiver<RoomMessage>,
}

// ---------------------------------------------------------------------------
// Wire format for gossipsub payloads
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct WireMessage {
    nickname: String,
    content: String,
}

// ---------------------------------------------------------------------------
// Combined libp2p behaviour
// ---------------------------------------------------------------------------

#[derive(libp2p::swarm::NetworkBehaviour)]
struct NodeBehaviour {
    gossipsub: gossipsub::Behaviour,
    mdns: mdns::tokio::Behaviour,
}

// ---------------------------------------------------------------------------
// Spawn the real libp2p node
// ---------------------------------------------------------------------------

pub fn spawn_node(config: NetworkConfig) -> anyhow::Result<NetworkHandle> {
    let mut swarm = libp2p::SwarmBuilder::with_new_identity()
        .with_tokio()
        .with_tcp(
            tcp::Config::default(),
            noise::Config::new,
            yamux::Config::default,
        )?
        .with_behaviour(|key| {
            let gs_config = gossipsub::ConfigBuilder::default()
                .heartbeat_interval(Duration::from_secs(1))
                .build()
                .map_err(|msg| io::Error::new(io::ErrorKind::Other, msg))?;

            let gossipsub = gossipsub::Behaviour::new(
                gossipsub::MessageAuthenticity::Signed(key.clone()),
                gs_config,
            )
            .map_err(|msg| io::Error::new(io::ErrorKind::Other, msg))?;

            let mdns =
                mdns::tokio::Behaviour::new(mdns::Config::default(), key.public().to_peer_id())?;

            Ok(NodeBehaviour { gossipsub, mdns })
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

    let (status_tx, status_rx) = watch::channel(NetworkStatus::default());
    let (log_tx, log_rx) = mpsc::channel(256);
    let (msg_out_tx, msg_out_rx) = mpsc::channel::<String>(64);
    let (msg_in_tx, msg_in_rx) = mpsc::channel(256);

    tokio::spawn(run_event_loop(
        swarm, config, topic, status_tx, log_tx, msg_out_rx, msg_in_tx,
    ));

    Ok(NetworkHandle {
        status_rx,
        log_rx,
        message_tx: msg_out_tx,
        message_rx: msg_in_rx,
    })
}

// ---------------------------------------------------------------------------
// Event loop
// ---------------------------------------------------------------------------

fn next_event(seq: &mut u64, detail: NetworkEventDetail) -> NetworkEvent {
    *seq += 1;
    NetworkEvent {
        sequence: *seq,
        detail,
    }
}

async fn run_event_loop(
    mut swarm: libp2p::Swarm<NodeBehaviour>,
    config: NetworkConfig,
    topic: gossipsub::IdentTopic,
    status_tx: watch::Sender<NetworkStatus>,
    log_tx: mpsc::Sender<NetworkEvent>,
    mut msg_out_rx: mpsc::Receiver<String>,
    msg_in_tx: mpsc::Sender<RoomMessage>,
) {
    let mut seq: u64 = 0;
    let mut connected: HashSet<PeerId> = HashSet::new();

    let _ = log_tx
        .send(next_event(
            &mut seq,
            NetworkEventDetail::NodeStarted {
                nickname: config.nickname.clone(),
            },
        ))
        .await;

    loop {
        tokio::select! {
            event = swarm.select_next_some() => {
                match event {
                    SwarmEvent::NewListenAddr { address, .. } => {
                        info!(%address, "listening");
                    }

                    // ----- mDNS discovery -----
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Mdns(
                        mdns::Event::Discovered(list),
                    )) => {
                        for (peer_id, addr) in list {
                            debug!(%peer_id, %addr, "mDNS discovered");
                            swarm
                                .behaviour_mut()
                                .gossipsub
                                .add_explicit_peer(&peer_id);
                            let _ = log_tx
                                .send(next_event(
                                    &mut seq,
                                    NetworkEventDetail::PeerDiscovered {
                                        peer_id: peer_id.to_string(),
                                    },
                                ))
                                .await;
                        }
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Mdns(
                        mdns::Event::Expired(list),
                    )) => {
                        for (peer_id, _) in list {
                            debug!(%peer_id, "mDNS expired");
                            swarm
                                .behaviour_mut()
                                .gossipsub
                                .remove_explicit_peer(&peer_id);
                        }
                    }

                    // ----- gossipsub messages -----
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Gossipsub(
                        gossipsub::Event::Message { message, .. },
                    )) => {
                        if let Ok(wire) =
                            serde_json::from_slice::<WireMessage>(&message.data)
                        {
                            let peer_id = message
                                .source
                                .map(|p| p.to_string())
                                .unwrap_or_else(|| "unknown".to_owned());
                            let _ = msg_in_tx
                                .send(RoomMessage {
                                    peer_id,
                                    nickname: wire.nickname,
                                    room_id: config.room_topic.clone(),
                                    content: wire.content,
                                })
                                .await;
                        } else {
                            warn!("failed to parse gossipsub message");
                        }
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Gossipsub(
                        gossipsub::Event::Subscribed { peer_id, topic },
                    )) => {
                        debug!(%peer_id, %topic, "remote peer subscribed");
                        let _ = log_tx
                            .send(next_event(
                                &mut seq,
                                NetworkEventDetail::RoomSubscriptionChanged {
                                    room_id: topic.to_string(),
                                    subscribed: true,
                                },
                            ))
                            .await;
                    }

                    // ----- connection lifecycle -----
                    SwarmEvent::ConnectionEstablished { peer_id, .. } => {
                        connected.insert(peer_id);
                        let count = connected.len();
                        debug!(%peer_id, count, "connection established");

                        if count == 1 {
                            let _ = log_tx
                                .send(next_event(
                                    &mut seq,
                                    NetworkEventDetail::ConnectionModeChanged {
                                        mode: ConnectionMode::Direct,
                                    },
                                ))
                                .await;
                        }
                        send_status(&status_tx, &connected);
                    }
                    SwarmEvent::ConnectionClosed { peer_id, .. } => {
                        connected.remove(&peer_id);
                        let count = connected.len();
                        debug!(%peer_id, count, "connection closed");

                        if count == 0 {
                            let _ = log_tx
                                .send(next_event(
                                    &mut seq,
                                    NetworkEventDetail::ConnectionModeChanged {
                                        mode: ConnectionMode::Offline,
                                    },
                                ))
                                .await;
                        }
                        send_status(&status_tx, &connected);
                    }

                    _ => {}
                }
            }

            Some(text) = msg_out_rx.recv() => {
                let wire = WireMessage {
                    nickname: config.nickname.clone(),
                    content: text,
                };
                if let Ok(data) = serde_json::to_vec(&wire) {
                    if let Err(e) = swarm
                        .behaviour_mut()
                        .gossipsub
                        .publish(topic.clone(), data)
                    {
                        warn!("publish failed: {e}");
                    }
                }
            }
        }
    }
}

fn send_status(tx: &watch::Sender<NetworkStatus>, connected: &HashSet<PeerId>) {
    let count = connected.len();
    let _ = tx.send(NetworkStatus {
        relay_enabled: false,
        rendezvous_nodes: vec![],
        connection_mode: if count > 0 {
            ConnectionMode::Direct
        } else {
            ConnectionMode::Offline
        },
        connected_peers: count,
    });
}
