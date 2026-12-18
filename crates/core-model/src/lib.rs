use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatEvent {
    pub event_id: String,
    pub room_id: String,
    pub author_pubkey: Vec<u8>,
    pub nickname: String,
    pub seq: u64,
    pub lamport_ts: u64,
    pub kind: EventKind,
    pub body: Vec<u8>,
    pub signature: Vec<u8>,
}

impl ChatEvent {
    /// Use the same fallback for live messages and local history.
    pub fn display_name(&self) -> String {
        if self.nickname.is_empty() {
            self.author_pubkey
                .iter()
                .take(8)
                .map(|b| format!("{b:02x}"))
                .collect()
        } else {
            self.nickname.clone()
        }
    }

    pub fn signable_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend(self.event_id.as_bytes());
        buf.extend(self.room_id.as_bytes());
        buf.extend(&self.author_pubkey);
        buf.extend(self.nickname.as_bytes());
        buf.extend(self.seq.to_le_bytes());
        buf.extend(self.lamport_ts.to_le_bytes());
        buf.extend(format!("{:?}", self.kind).as_bytes());
        buf.extend(&self.body);
        buf
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum EventKind {
    Message,
    // Preserve the signed wire names and SQLite history of earlier peers.
    Join,
    Leave,
    NickUpdate,
    RoomCreate,
    RoomMetaUpdate,
    GrantOp,
    RevokeOp,
    Ban,
    Unban,
    HistoryRequest,
    HistoryOffer,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ConnectionMode {
    Offline,
    Direct,
    Relayed,
}

impl fmt::Display for ConnectionMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Offline => "offline",
            Self::Direct => "direct",
            Self::Relayed => "relayed",
        };

        f.write_str(label)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkStatus {
    pub relay_enabled: bool,
    pub relay_nodes: Vec<String>,
    pub nat_status: String,
    pub rendezvous_nodes: Vec<String>,
    pub connection_mode: ConnectionMode,
    pub connected_peers: usize,
}

impl Default for NetworkStatus {
    fn default() -> Self {
        Self {
            relay_enabled: false,
            relay_nodes: Vec::new(),
            nat_status: "unknown".to_owned(),
            rendezvous_nodes: Vec::new(),
            connection_mode: ConnectionMode::Offline,
            connected_peers: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RoomMessage {
    pub peer_id: String,
    pub nickname: String,
    pub room_id: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SendOutcome {
    Published {
        room_id: String,
        event_id: String,
        seq: u64,
        lamport_ts: u64,
    },
    Failed {
        room_id: String,
        reason: String,
    },
}

impl SendOutcome {
    pub fn is_success(&self) -> bool {
        matches!(self, Self::Published { .. })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkEvent {
    pub sequence: u64,
    pub detail: NetworkEventDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum NetworkEventDetail {
    NodeStarted {
        nickname: String,
    },
    PeerDiscovered {
        peer_id: String,
    },
    DialStarted {
        peer_id: String,
    },
    DialFailed {
        peer_id: String,
        reason: String,
    },
    IdentifyCompleted {
        peer_id: String,
    },
    RoomSubscriptionChanged {
        room_id: String,
        subscribed: bool,
    },
    MessagePublished {
        room_id: String,
        event_id: String,
    },
    MessagePublishFailed {
        room_id: String,
        reason: String,
    },
    RelayReservation {
        active: bool,
        node: Option<String>,
    },
    RelayCircuitEstablished {
        peer_id: String,
        direction: String,
    },
    HolePunchResult {
        peer_id: String,
        success: bool,
    },
    AutoNatStatusChanged {
        old: String,
        new: String,
    },
    ConnectionModeChanged {
        mode: ConnectionMode,
    },
    ListeningOn {
        address: String,
    },
    RendezvousRegisterStart {
        namespace: String,
        server: String,
    },
    RendezvousRegisterSuccess {
        namespace: String,
        server: String,
    },
    RendezvousRegisterFailed {
        namespace: String,
        server: String,
        reason: String,
    },
    RendezvousDiscoverStart {
        namespace: String,
        server: String,
    },
    RendezvousDiscovered {
        peer_id: String,
        server: String,
    },
    RendezvousDiscoverComplete {
        namespace: String,
        server: String,
        count: usize,
    },
    RendezvousDiscoverFailed {
        namespace: String,
        server: String,
        reason: String,
    },
}

impl fmt::Display for NetworkEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.detail {
            NetworkEventDetail::NodeStarted { nickname } => {
                write!(f, "#{:03} node started as {nickname}", self.sequence)
            }
            NetworkEventDetail::PeerDiscovered { peer_id } => {
                write!(f, "#{:03} discovered peer {peer_id}", self.sequence)
            }
            NetworkEventDetail::DialStarted { peer_id } => {
                write!(f, "#{:03} dial started for {peer_id}", self.sequence)
            }
            NetworkEventDetail::DialFailed { peer_id, reason } => {
                write!(
                    f,
                    "#{:03} dial failed for {peer_id}: {reason}",
                    self.sequence
                )
            }
            NetworkEventDetail::IdentifyCompleted { peer_id } => {
                write!(f, "#{:03} identify completed for {peer_id}", self.sequence)
            }
            NetworkEventDetail::RoomSubscriptionChanged {
                room_id,
                subscribed,
            } => {
                let state = if *subscribed { "joined" } else { "left" };
                write!(f, "#{:03} {state} room {room_id}", self.sequence)
            }
            NetworkEventDetail::MessagePublished { room_id, event_id } => {
                write!(
                    f,
                    "#{:03} published message {event_id} to {room_id}",
                    self.sequence
                )
            }
            NetworkEventDetail::MessagePublishFailed { room_id, reason } => {
                write!(
                    f,
                    "#{:03} publish failed for {room_id}: {reason}",
                    self.sequence
                )
            }
            NetworkEventDetail::RelayReservation { active, node } => match (active, node) {
                (true, Some(node)) => {
                    write!(
                        f,
                        "#{:03} relay reservation active via {node}",
                        self.sequence
                    )
                }
                (true, None) => write!(f, "#{:03} relay reservation active", self.sequence),
                (false, Some(node)) => {
                    write!(
                        f,
                        "#{:03} relay reservation inactive via {node}",
                        self.sequence
                    )
                }
                (false, None) => write!(f, "#{:03} relay reservation inactive", self.sequence),
            },
            NetworkEventDetail::RelayCircuitEstablished { peer_id, direction } => {
                write!(
                    f,
                    "#{:03} relay circuit established ({direction}) with {peer_id}",
                    self.sequence
                )
            }
            NetworkEventDetail::HolePunchResult { peer_id, success } => {
                let outcome = if *success { "succeeded" } else { "failed" };
                write!(
                    f,
                    "#{:03} hole punch {outcome} for {peer_id}",
                    self.sequence
                )
            }
            NetworkEventDetail::AutoNatStatusChanged { old, new } => {
                write!(
                    f,
                    "#{:03} NAT status changed: {old} -> {new}",
                    self.sequence
                )
            }
            NetworkEventDetail::ConnectionModeChanged { mode } => {
                write!(f, "#{:03} connection mode -> {mode}", self.sequence)
            }
            NetworkEventDetail::ListeningOn { address } => {
                write!(f, "#{:03} listening on {address}", self.sequence)
            }
            NetworkEventDetail::RendezvousRegisterStart { namespace, server } => {
                write!(
                    f,
                    "#{:03} rendezvous register start ns={namespace} server={server}",
                    self.sequence
                )
            }
            NetworkEventDetail::RendezvousRegisterSuccess { namespace, server } => {
                write!(
                    f,
                    "#{:03} rendezvous registered ns={namespace} server={server}",
                    self.sequence
                )
            }
            NetworkEventDetail::RendezvousRegisterFailed {
                namespace,
                server,
                reason,
            } => {
                write!(
                    f,
                    "#{:03} rendezvous register failed ns={namespace} server={server}: {reason}",
                    self.sequence
                )
            }
            NetworkEventDetail::RendezvousDiscoverStart { namespace, server } => {
                write!(
                    f,
                    "#{:03} rendezvous discover start ns={namespace} server={server}",
                    self.sequence
                )
            }
            NetworkEventDetail::RendezvousDiscovered { peer_id, server } => {
                write!(
                    f,
                    "#{:03} rendezvous discovered peer {peer_id} via {server}",
                    self.sequence
                )
            }
            NetworkEventDetail::RendezvousDiscoverComplete {
                namespace,
                server,
                count,
            } => {
                write!(
                    f,
                    "#{:03} rendezvous discover complete ns={namespace} server={server} found={count}",
                    self.sequence
                )
            }
            NetworkEventDetail::RendezvousDiscoverFailed {
                namespace,
                server,
                reason,
            } => {
                write!(
                    f,
                    "#{:03} rendezvous discover failed ns={namespace} server={server}: {reason}",
                    self.sequence
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_event() -> ChatEvent {
        ChatEvent {
            event_id: "e1".to_owned(),
            room_id: "room-a".to_owned(),
            author_pubkey: vec![1, 2, 3],
            nickname: "alice".to_owned(),
            seq: 42,
            lamport_ts: 100,
            kind: EventKind::Message,
            body: b"hello".to_vec(),
            signature: vec![],
        }
    }

    #[test]
    fn signable_bytes_are_deterministic() {
        let event = sample_event();
        assert_eq!(event.signable_bytes(), event.signable_bytes());
    }

    #[test]
    fn signable_bytes_exclude_signature() {
        let mut event = sample_event();
        let before = event.signable_bytes();
        event.signature = vec![99, 100, 101];
        assert_eq!(before, event.signable_bytes());
    }

    #[test]
    fn signable_bytes_differ_for_different_content() {
        let e1 = sample_event();
        let mut e2 = e1.clone();
        e2.body = b"goodbye".to_vec();
        assert_ne!(e1.signable_bytes(), e2.signable_bytes());
    }

    #[test]
    fn rendezvous_event_display_formatting() {
        let event = NetworkEvent {
            sequence: 5,
            detail: NetworkEventDetail::RendezvousRegisterSuccess {
                namespace: "relay-global".to_owned(),
                server: "12D3KooW...".to_owned(),
            },
        };
        let s = format!("{event}");
        assert!(s.contains("rendezvous registered"));
        assert!(s.contains("relay-global"));

        let event2 = NetworkEvent {
            sequence: 6,
            detail: NetworkEventDetail::RendezvousDiscovered {
                peer_id: "12D3KooW...abc".to_owned(),
                server: "12D3KooW...srv".to_owned(),
            },
        };
        let s2 = format!("{event2}");
        assert!(s2.contains("rendezvous discovered peer"));
        assert!(s2.contains("12D3KooW...abc"));

        let event3 = NetworkEvent {
            sequence: 7,
            detail: NetworkEventDetail::RendezvousDiscoverComplete {
                namespace: "relay-global".to_owned(),
                server: "srv".to_owned(),
                count: 3,
            },
        };
        let s3 = format!("{event3}");
        assert!(s3.contains("found=3"));
    }
}
