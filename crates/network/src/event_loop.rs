use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures::StreamExt;
use libp2p::swarm::SwarmEvent;
use libp2p::{Multiaddr, PeerId, autonat, gossipsub, relay, rendezvous};
use relay_core_model::{
    ChatEvent, ConnectionMode, NetworkEvent, NetworkEventDetail, NetworkStatus, SendOutcome,
};
use relay_crypto::Identity;
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

use crate::message::{
    decode_room_message, publish_outbound_message, reply_with_send_outcome, verify_chat_event,
};
use crate::{NetworkCommand, NetworkConfig, NodeBehaviourEvent, OutboundMessage};

/// Monotonic sequence counter shared inside the event loop.
static SEQ_COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_event(detail: NetworkEventDetail) -> NetworkEvent {
    NetworkEvent {
        sequence: SEQ_COUNTER.fetch_add(1, Ordering::Relaxed) + 1,
        detail,
    }
}

fn send_status(
    tx: &watch::Sender<NetworkStatus>,
    connected: &HashSet<PeerId>,
    registered: &HashSet<PeerId>,
    relay_enabled: bool,
    relay_reserved: &HashSet<PeerId>,
    nat_status: &str,
) {
    let count = connected.len();
    let rendezvous_nodes: Vec<String> = registered.iter().map(|p| p.to_string()).collect();
    let relay_nodes: Vec<String> = relay_reserved.iter().map(|p| p.to_string()).collect();
    let connection_mode = if count == 0 {
        ConnectionMode::Offline
    } else if !relay_reserved.is_empty() && nat_status == "private" {
        ConnectionMode::Relayed
    } else {
        ConnectionMode::Direct
    };
    let _ = tx.send(NetworkStatus {
        relay_enabled,
        relay_nodes,
        nat_status: nat_status.to_owned(),
        rendezvous_nodes,
        connection_mode,
        connected_peers: count,
    });
}

fn nat_status_label(status: &autonat::v1::NatStatus) -> String {
    match status {
        autonat::v1::NatStatus::Public(addr) => format!("public ({addr})"),
        autonat::v1::NatStatus::Private => "private".to_owned(),
        autonat::v1::NatStatus::Unknown => "unknown".to_owned(),
    }
}

pub(crate) async fn run_event_loop(
    mut swarm: libp2p::Swarm<crate::NodeBehaviour>,
    config: NetworkConfig,
    identity: Identity,
    initial_topic: gossipsub::IdentTopic,
    status_tx: watch::Sender<NetworkStatus>,
    log_tx: mpsc::Sender<NetworkEvent>,
    mut msg_out_rx: mpsc::Receiver<OutboundMessage>,
    msg_in_tx: mpsc::Sender<crate::RoomMessage>,
    event_out_tx: mpsc::Sender<ChatEvent>,
    mut cmd_rx: mpsc::Receiver<NetworkCommand>,
    rendezvous_peers: Vec<(PeerId, Multiaddr)>,
    rendezvous_ns: Option<rendezvous::Namespace>,
    relay_peers: Vec<(PeerId, Multiaddr)>,
) {
    let mut connected: HashSet<PeerId> = HashSet::new();
    let mut discovered: HashSet<PeerId> = HashSet::new();
    let mut local_seq: u64 = 0;
    let mut lamport_ts: u64 = 0;

    // Track subscribed rooms → gossipsub topics.
    let mut topics: HashMap<String, gossipsub::IdentTopic> = HashMap::new();
    topics.insert(config.room_topic.clone(), initial_topic);

    // Rendezvous state: track which servers we've registered with after identify.
    let rendezvous_server_set: HashSet<PeerId> =
        rendezvous_peers.iter().map(|(pid, _)| *pid).collect();
    let rendezvous_addrs: HashMap<PeerId, Multiaddr> = rendezvous_peers.into_iter().collect();
    let mut registered_servers: HashSet<PeerId> = HashSet::new();
    let rendezvous_namespace = config.rendezvous_namespace.clone();

    // Relay state.
    let relay_server_set: HashSet<PeerId> = relay_peers.iter().map(|(pid, _)| *pid).collect();
    let relay_addrs: HashMap<PeerId, Multiaddr> = relay_peers.into_iter().collect();
    let mut relay_reserved: HashSet<PeerId> = HashSet::new();
    let relay_enabled = config.relay_enabled;
    let mut nat_status_str = "unknown".to_owned();

    // Re-register / re-discover interval.
    let mut rendezvous_tick = tokio::time::interval(Duration::from_secs(30));
    rendezvous_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let _ = log_tx
        .send(next_event(NetworkEventDetail::NodeStarted {
            nickname: config.nickname.clone(),
        }))
        .await;

    loop {
        tokio::select! {
            event = swarm.select_next_some() => {
                match event {
                    SwarmEvent::NewListenAddr { address, .. } => {
                        info!(%address, "listening");
                        let _ = log_tx
                            .send(next_event(NetworkEventDetail::ListeningOn {
                                address: address.to_string(),
                            }))
                            .await;
                    }

                    // ----- mDNS discovery -----
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Mdns(
                        libp2p::mdns::Event::Discovered(list),
                    )) => {
                        for (peer_id, addr) in list {
                            debug!(%peer_id, %addr, "mDNS discovered");
                            swarm
                                .behaviour_mut()
                                .gossipsub
                                .add_explicit_peer(&peer_id);
                            if discovered.insert(peer_id) {
                                let _ = log_tx
                                    .send(next_event(
                                        NetworkEventDetail::PeerDiscovered {
                                            peer_id: peer_id.to_string(),
                                        },
                                    ))
                                    .await;
                            }
                        }
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Mdns(
                        libp2p::mdns::Event::Expired(list),
                    )) => {
                        for (peer_id, _) in list {
                            debug!(%peer_id, "mDNS expired");
                            discovered.remove(&peer_id);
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
                        match serde_json::from_slice::<ChatEvent>(&message.data) {
                            Ok(chat_event) => {
                                if verify_chat_event(&chat_event) {
                                    // Advance lamport clock
                                    lamport_ts = lamport_ts.max(chat_event.lamport_ts) + 1;

                                    let _ = event_out_tx.try_send(chat_event.clone());

                                    let peer_id = message
                                        .source
                                        .map(|p| p.to_string())
                                        .unwrap_or_else(|| "unknown".to_owned());
                                    if let Some(room_message) =
                                        decode_room_message(peer_id, chat_event)
                                    {
                                        let _ = msg_in_tx
                                            .send(room_message)
                                            .await;
                                    };
                                } else {
                                    warn!("dropped message with invalid signature");
                                }
                            }
                            Err(e) => {
                                warn!("failed to parse gossipsub message: {e}");
                            }
                        }
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Gossipsub(
                        gossipsub::Event::Subscribed { peer_id, topic },
                    )) => {
                        debug!(%peer_id, %topic, "remote peer subscribed");
                        let _ = log_tx
                            .send(next_event(
                                NetworkEventDetail::RoomSubscriptionChanged {
                                    room_id: topic.to_string(),
                                    subscribed: true,
                                },
                            ))
                            .await;
                    }

                    // ----- connection lifecycle -----
                    SwarmEvent::Dialing { peer_id, .. } => {
                        if let Some(peer_id) = peer_id {
                            let _ = log_tx
                                .send(next_event(
                                    NetworkEventDetail::DialStarted {
                                        peer_id: peer_id.to_string(),
                                    },
                                ))
                                .await;
                        }
                    }
                    SwarmEvent::OutgoingConnectionError { peer_id, error, .. } => {
                        let pid = peer_id
                            .map(|p| p.to_string())
                            .unwrap_or_else(|| "unknown".to_owned());
                        let _ = log_tx
                            .send(next_event(
                                NetworkEventDetail::DialFailed {
                                    peer_id: pid,
                                    reason: error.to_string(),
                                },
                            ))
                            .await;
                    }
                    SwarmEvent::ConnectionEstablished { peer_id, .. } => {
                        connected.insert(peer_id);
                        let count = connected.len();
                        debug!(%peer_id, count, "connection established");

                        let _ = log_tx
                            .send(next_event(
                                NetworkEventDetail::IdentifyCompleted {
                                    peer_id: peer_id.to_string(),
                                },
                            ))
                            .await;

                        if count == 1 {
                            let _ = log_tx
                                .send(next_event(
                                    NetworkEventDetail::ConnectionModeChanged {
                                        mode: ConnectionMode::Direct,
                                    },
                                ))
                                .await;
                        }
                        send_status(&status_tx, &connected, &registered_servers, relay_enabled, &relay_reserved, &nat_status_str);
                    }
                    SwarmEvent::ConnectionClosed { peer_id, .. } => {
                        connected.remove(&peer_id);
                        let count = connected.len();
                        debug!(%peer_id, count, "connection closed");

                        if count == 0 {
                            let _ = log_tx
                                .send(next_event(
                                    NetworkEventDetail::ConnectionModeChanged {
                                        mode: ConnectionMode::Offline,
                                    },
                                ))
                                .await;
                        }
                        send_status(&status_tx, &connected, &registered_servers, relay_enabled, &relay_reserved, &nat_status_str);
                    }

                    // ----- identify -----
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Identify(
                        libp2p::identify::Event::Received { peer_id, info, .. },
                    )) => {
                        debug!(%peer_id, protocol_version = %info.protocol_version, "identify received");

                        // If this peer is a rendezvous server we haven't
                        // registered with yet, register now.
                        if rendezvous_server_set.contains(&peer_id)
                            && !registered_servers.contains(&peer_id)
                        {
                            if let Some(ns) = rendezvous_ns.clone() {
                                let server_str = peer_id.to_string();
                                let _ = log_tx
                                    .send(next_event(
                                        NetworkEventDetail::RendezvousRegisterStart {
                                            namespace: rendezvous_namespace.clone(),
                                            server: server_str,
                                        },
                                    ))
                                    .await;

                                let _ = swarm.behaviour_mut().rendezvous.register(
                                    ns,
                                    peer_id,
                                    None,
                                );
                            }
                        }
                    }

                    // ----- rendezvous client events -----
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Rendezvous(
                        rendezvous::client::Event::Registered {
                            rendezvous_node,
                            namespace,
                            ..
                        },
                    )) => {
                        let server_str = rendezvous_node.to_string();
                        info!(%rendezvous_node, %namespace, "rendezvous registered");
                        registered_servers.insert(rendezvous_node);
                        send_status(&status_tx, &connected, &registered_servers, relay_enabled, &relay_reserved, &nat_status_str);
                        let _ = log_tx
                            .send(next_event(
                                NetworkEventDetail::RendezvousRegisterSuccess {
                                    namespace: namespace.to_string(),
                                    server: server_str.clone(),
                                },
                            ))
                            .await;

                        // Now discover peers.
                        if let Some(ns) = rendezvous_ns.clone() {
                            let _ = log_tx
                                .send(next_event(
                                    NetworkEventDetail::RendezvousDiscoverStart {
                                        namespace: rendezvous_namespace.clone(),
                                        server: server_str,
                                    },
                                ))
                                .await;
                            swarm.behaviour_mut().rendezvous.discover(
                                Some(ns),
                                None,
                                None,
                                rendezvous_node,
                            );
                        }
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Rendezvous(
                        rendezvous::client::Event::RegisterFailed {
                            rendezvous_node,
                            namespace,
                            error,
                        },
                    )) => {
                        warn!(%rendezvous_node, %namespace, ?error, "rendezvous register failed");
                        let _ = log_tx
                            .send(next_event(
                                NetworkEventDetail::RendezvousRegisterFailed {
                                    namespace: namespace.to_string(),
                                    server: rendezvous_node.to_string(),
                                    reason: format!("{error:?}"),
                                },
                            ))
                            .await;
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Rendezvous(
                        rendezvous::client::Event::Discovered {
                            rendezvous_node,
                            registrations,
                            ..
                        },
                    )) => {
                        let server_str = rendezvous_node.to_string();
                        let mut count = 0usize;
                        let local_peer = *swarm.local_peer_id();
                        for registration in &registrations {
                            let peer_id = registration.record.peer_id();
                            if peer_id == local_peer {
                                continue;
                            }
                            count += 1;
                            debug!(%peer_id, "rendezvous discovered peer");
                            let _ = log_tx
                                .send(next_event(
                                    NetworkEventDetail::RendezvousDiscovered {
                                        peer_id: peer_id.to_string(),
                                        server: server_str.clone(),
                                    },
                                ))
                                .await;

                            // Add as explicit gossipsub peer and dial.
                            swarm.behaviour_mut().gossipsub.add_explicit_peer(&peer_id);
                            for addr in registration.record.addresses() {
                                let dial_addr = addr.clone()
                                    .with(libp2p::multiaddr::Protocol::P2p(peer_id));
                                if let Err(e) = swarm.dial(dial_addr) {
                                    debug!(%peer_id, %e, "rendezvous dial failed");
                                }
                            }

                            discovered.insert(peer_id);
                        }

                        let _ = log_tx
                            .send(next_event(
                                NetworkEventDetail::RendezvousDiscoverComplete {
                                    namespace: rendezvous_namespace.clone(),
                                    server: server_str,
                                    count,
                                },
                            ))
                            .await;
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Rendezvous(
                        rendezvous::client::Event::DiscoverFailed {
                            rendezvous_node,
                            namespace,
                            error,
                        },
                    )) => {
                        warn!(%rendezvous_node, ?namespace, ?error, "rendezvous discover failed");
                        let ns_str = namespace
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "<all>".to_owned());
                        let _ = log_tx
                            .send(next_event(
                                NetworkEventDetail::RendezvousDiscoverFailed {
                                    namespace: ns_str,
                                    server: rendezvous_node.to_string(),
                                    reason: format!("{error:?}"),
                                },
                            ))
                            .await;
                    }

                    // ----- relay client events -----
                    SwarmEvent::Behaviour(NodeBehaviourEvent::RelayClient(
                        relay::client::Event::ReservationReqAccepted {
                            relay_peer_id,
                            renewal,
                            ..
                        },
                    )) => {
                        let node_str = relay_peer_id.to_string();
                        info!(%relay_peer_id, renewal, "relay reservation accepted");
                        relay_reserved.insert(relay_peer_id);
                        let _ = log_tx
                            .send(next_event(NetworkEventDetail::RelayReservation {
                                active: true,
                                node: Some(node_str),
                            }))
                            .await;
                        send_status(&status_tx, &connected, &registered_servers, relay_enabled, &relay_reserved, &nat_status_str);
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::RelayClient(
                        relay::client::Event::OutboundCircuitEstablished {
                            relay_peer_id,
                            ..
                        },
                    )) => {
                        info!(%relay_peer_id, "outbound relay circuit established");
                        let _ = log_tx
                            .send(next_event(NetworkEventDetail::RelayCircuitEstablished {
                                peer_id: relay_peer_id.to_string(),
                                direction: "outbound".to_owned(),
                            }))
                            .await;
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::RelayClient(
                        relay::client::Event::InboundCircuitEstablished {
                            src_peer_id,
                            ..
                        },
                    )) => {
                        info!(%src_peer_id, "inbound relay circuit established");
                        let _ = log_tx
                            .send(next_event(NetworkEventDetail::RelayCircuitEstablished {
                                peer_id: src_peer_id.to_string(),
                                direction: "inbound".to_owned(),
                            }))
                            .await;
                    }

                    // ----- dcutr (hole punching) -----
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Dcutr(event)) => {
                        let peer_id = event.remote_peer_id.to_string();
                        let success = event.result.is_ok();
                        if success {
                            info!(peer_id = %event.remote_peer_id, "hole punch succeeded");
                        } else {
                            warn!(peer_id = %event.remote_peer_id, "hole punch failed");
                        }
                        let _ = log_tx
                            .send(next_event(NetworkEventDetail::HolePunchResult {
                                peer_id,
                                success,
                            }))
                            .await;
                        if success {
                            send_status(&status_tx, &connected, &registered_servers, relay_enabled, &relay_reserved, &nat_status_str);
                        }
                    }

                    // ----- autonat -----
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Autonat(
                        autonat::v1::Event::StatusChanged { old, new },
                    )) => {
                        let old_str = nat_status_label(&old);
                        let new_str = nat_status_label(&new);
                        info!(old = %old_str, new = %new_str, "NAT status changed");
                        nat_status_str = new_str.clone();
                        let _ = log_tx
                            .send(next_event(NetworkEventDetail::AutoNatStatusChanged {
                                old: old_str,
                                new: new_str,
                            }))
                            .await;
                        send_status(&status_tx, &connected, &registered_servers, relay_enabled, &relay_reserved, &nat_status_str);
                    }
                    SwarmEvent::Behaviour(NodeBehaviourEvent::Autonat(_)) => {
                        // Inbound/outbound probe events — debug-level only.
                    }

                    _ => {}
                }
            }

            Some(outbound) = msg_out_rx.recv() => {
                let next_seq = local_seq + 1;
                let next_lamport_ts = lamport_ts + 1;

                let topic = match topics.get(&outbound.room_id) {
                    Some(t) => t.clone(),
                    None => {
                        let outcome = SendOutcome::Failed {
                            room_id: outbound.room_id.clone(),
                            reason: format!("not subscribed to room {}", outbound.room_id),
                        };
                        reply_with_send_outcome(outbound.result_tx, outcome);
                        continue;
                    }
                };

                let (outcome, maybe_event) = publish_outbound_message(
                    &identity,
                    &config.nickname,
                    &outbound.room_id,
                    next_seq,
                    next_lamport_ts,
                    outbound.text,
                    |chat_event| {
                        let payload = serde_json::to_vec(chat_event)
                            .map_err(|e| format!("serialize failed: {e}"))?;
                        swarm
                            .behaviour_mut()
                            .gossipsub
                            .publish(topic.clone(), payload)
                            .map(|_| ())
                            .map_err(|e| format!("publish failed: {e}"))
                    },
                );

                match &outcome {
                    SendOutcome::Published {
                        room_id, event_id, ..
                    } => {
                        local_seq = next_seq;
                        lamport_ts = next_lamport_ts;
                        if let Some(chat_event) = maybe_event {
                            let _ = event_out_tx.try_send(chat_event);
                        }
                        let _ = log_tx
                            .send(next_event(NetworkEventDetail::MessagePublished {
                                room_id: room_id.clone(),
                                event_id: event_id.clone(),
                            }))
                            .await;
                    }
                    SendOutcome::Failed { room_id, reason } => {
                        warn!(room_id, reason, "publish failed");
                        let _ = log_tx
                            .send(next_event(NetworkEventDetail::MessagePublishFailed {
                                room_id: room_id.clone(),
                                reason: reason.clone(),
                            }))
                            .await;
                    }
                }

                reply_with_send_outcome(outbound.result_tx, outcome);
            }

            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    NetworkCommand::JoinRoom { room_id, result_tx } => {
                        if topics.contains_key(&room_id) {
                            let _ = result_tx.send(Ok(()));
                            let _ = log_tx
                                .send(next_event(
                                    NetworkEventDetail::RoomSubscriptionChanged {
                                        room_id,
                                        subscribed: true,
                                    },
                                ))
                                .await;
                            continue;
                        }
                        let topic = gossipsub::IdentTopic::new(&room_id);
                        match swarm.behaviour_mut().gossipsub.subscribe(&topic) {
                            Ok(_) => {
                                topics.insert(room_id.clone(), topic);
                                let _ = result_tx.send(Ok(()));
                                let _ = log_tx
                                    .send(next_event(
                                        NetworkEventDetail::RoomSubscriptionChanged {
                                            room_id,
                                            subscribed: true,
                                        },
                                    ))
                                    .await;
                            }
                            Err(e) => {
                                let _ = result_tx.send(Err(format!("{e}")));
                                warn!(room_id, %e, "failed to subscribe to room");
                            }
                        }
                    }
                    NetworkCommand::LeaveRoom { room_id, result_tx } => {
                        if let Some(topic) = topics.remove(&room_id) {
                            let _ = swarm.behaviour_mut().gossipsub.unsubscribe(&topic);
                            let _ = result_tx.send(Ok(()));
                            let _ = log_tx
                                .send(next_event(
                                    NetworkEventDetail::RoomSubscriptionChanged {
                                        room_id,
                                        subscribed: false,
                                    },
                                ))
                                .await;
                        } else {
                            let _ = result_tx.send(Ok(()));
                        }
                    }
                }
            }

            _ = rendezvous_tick.tick() => {
                // Periodic re-register and re-discover with all known servers.
                for &server_pid in &rendezvous_server_set {
                    if connected.contains(&server_pid) {
                        if let Some(ns) = rendezvous_ns.clone() {
                            // Re-register to keep our registration alive.
                            let _ = swarm.behaviour_mut().rendezvous.register(
                                ns.clone(),
                                server_pid,
                                None,
                            );
                            // Discover new peers.
                            swarm.behaviour_mut().rendezvous.discover(
                                Some(ns),
                                None,
                                None,
                                server_pid,
                            );
                        }
                    } else {
                        // Try to reconnect to the rendezvous server.
                        if let Some(addr) = rendezvous_addrs.get(&server_pid) {
                            if let Err(e) = swarm.dial(addr.clone()) {
                                debug!(%server_pid, %e, "rendezvous reconnect dial failed");
                            }
                        }
                    }
                }

                // Periodic relay server reconnection.
                for &server_pid in &relay_server_set {
                    if !connected.contains(&server_pid) {
                        if let Some(addr) = relay_addrs.get(&server_pid) {
                            if let Err(e) = swarm.dial(addr.clone()) {
                                debug!(%server_pid, %e, "relay reconnect dial failed");
                            }
                        }
                    }
                }
            }
        }
    }
}
