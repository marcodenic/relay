use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatEvent {
    pub event_id: String,
    pub room_id: String,
    pub author_pubkey: Vec<u8>,
    pub seq: u64,
    pub lamport_ts: u64,
    pub kind: EventKind,
    pub body: Vec<u8>,
    pub signature: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum EventKind {
    Message,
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
    Punched,
    Relayed,
}

impl fmt::Display for ConnectionMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Offline => "offline",
            Self::Direct => "direct",
            Self::Punched => "punched",
            Self::Relayed => "relayed",
        };

        f.write_str(label)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkStatus {
    pub relay_enabled: bool,
    pub rendezvous_nodes: Vec<String>,
    pub connection_mode: ConnectionMode,
    pub connected_peers: usize,
}

impl Default for NetworkStatus {
    fn default() -> Self {
        Self {
            relay_enabled: false,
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
pub struct NetworkEvent {
    pub sequence: u64,
    pub detail: NetworkEventDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum NetworkEventDetail {
    NodeStarted { nickname: String },
    PeerDiscovered { peer_id: String },
    DialStarted { peer_id: String },
    DialFailed { peer_id: String, reason: String },
    IdentifyCompleted { peer_id: String },
    RoomSubscriptionChanged { room_id: String, subscribed: bool },
    RelayReservation { active: bool, node: Option<String> },
    HolePunchResult { peer_id: String, success: bool },
    ConnectionModeChanged { mode: ConnectionMode },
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
            NetworkEventDetail::HolePunchResult { peer_id, success } => {
                let outcome = if *success { "succeeded" } else { "failed" };
                write!(
                    f,
                    "#{:03} hole punch {outcome} for {peer_id}",
                    self.sequence
                )
            }
            NetworkEventDetail::ConnectionModeChanged { mode } => {
                write!(f, "#{:03} connection mode -> {mode}", self.sequence)
            }
        }
    }
}
