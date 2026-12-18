pub mod hosted;

use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::Result;
use relay_core_model::{ChatEvent, NetworkEvent, NetworkStatus, RoomMessage, SendOutcome};
use relay_network::{NetworkConfig, NetworkSender, spawn_node};
use relay_storage::Store;
use tokio::sync::{mpsc, watch};
use tracing::warn;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub nickname: String,
    pub listen_port: u16,
    pub room_id: String,
    /// Directory for persistent state (identity key + database).
    /// If `None`, identity is ephemeral and events are not stored.
    pub data_dir: Option<PathBuf>,
    /// Multiaddress strings to dial on startup.
    pub dial_addresses: Vec<String>,
    /// Rendezvous server multiaddresses (must include /p2p/<peer_id>).
    pub rendezvous_addresses: Vec<String>,
    /// Namespace for rendezvous registration/discovery.
    pub rendezvous_namespace: String,
    /// Whether rendezvous discovery is enabled.
    pub rendezvous_enabled: bool,
    /// Relay server multiaddresses (must include /p2p/<peer_id>).
    pub relay_addresses: Vec<String>,
    /// Whether relay circuit transport is enabled.
    pub relay_enabled: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            nickname: "guest".to_owned(),
            listen_port: 0,
            room_id: "#global".to_owned(),
            data_dir: None,
            dial_addresses: Vec::new(),
            rendezvous_addresses: Vec::new(),
            rendezvous_namespace: "relay-global".to_owned(),
            rendezvous_enabled: false,
            relay_addresses: Vec::new(),
            relay_enabled: false,
        }
    }
}

pub struct AppRuntime {
    pub status_rx: watch::Receiver<NetworkStatus>,
    pub log_rx: mpsc::Receiver<NetworkEvent>,
    pub message_rx: mpsc::Receiver<RoomMessage>,
    pub pubkey: Vec<u8>,
    /// Recent events loaded from the local store at startup (oldest first).
    pub recent_events: Vec<ChatEvent>,
    /// The libp2p PeerId for this node.
    pub local_peer_id: String,
    /// The currently active room for sending messages.
    pub active_room: String,
    /// Set of all rooms this node is subscribed to.
    pub joined_rooms: HashSet<String>,
    sender: NetworkSender,
    store: Option<Store>,
}

impl AppRuntime {
    /// Send a message to the active room (fire-and-forget).
    pub async fn queue_message(&self, text: String) -> Result<()> {
        self.sender.queue_message(&self.active_room, text).await
    }

    /// Send a message to the active room and wait for publish result.
    pub async fn send_message(&self, text: String) -> Result<SendOutcome> {
        self.sender.send_message(&self.active_room, text).await
    }

    /// Subscribe to a new room and set it as the active room.
    /// State is only updated after the network confirms the subscription.
    pub async fn join_room(&mut self, room_id: String) -> Result<()> {
        self.sender.join_room(room_id.clone()).await?;
        self.joined_rooms.insert(room_id.clone());
        self.active_room = room_id.clone();
        if let Some(store) = &self.store {
            store.join_room(&room_id)?;
        }
        Ok(())
    }

    /// Unsubscribe from a room. If it was the active room, switch to another.
    /// State is only updated after the network confirms the unsubscription.
    pub async fn leave_room(&mut self, room_id: String) -> Result<()> {
        self.sender.leave_room(room_id.clone()).await?;
        self.joined_rooms.remove(&room_id);
        if self.active_room == room_id {
            self.active_room = self.joined_rooms.iter().next().cloned().unwrap_or_default();
        }
        if let Some(store) = &self.store {
            store.leave_room(&room_id)?;
        }
        Ok(())
    }

    /// Switch the active room (must already be joined).
    pub fn set_active_room(&mut self, room_id: String) -> bool {
        if self.joined_rooms.contains(&room_id) {
            self.active_room = room_id;
            true
        } else {
            false
        }
    }
}

pub async fn start(config: AppConfig) -> Result<AppRuntime> {
    let active_room = config.room_id.clone();
    let identity_path = config.data_dir.as_ref().map(|d| d.join("identity.json"));

    let handle = spawn_node(NetworkConfig {
        nickname: config.nickname,
        listen_port: config.listen_port,
        room_topic: config.room_id.clone(),
        dial_addresses: config.dial_addresses,
        identity_path,
        rendezvous_addresses: config.rendezvous_addresses,
        rendezvous_namespace: config.rendezvous_namespace,
        rendezvous_enabled: config.rendezvous_enabled,
        relay_addresses: config.relay_addresses,
        relay_enabled: config.relay_enabled,
    })?;

    let status_rx = handle.status_rx;
    let log_rx = handle.log_rx;
    let sender = handle.sender;
    let message_rx = handle.message_rx;
    let pubkey = handle.pubkey;
    let event_rx = handle.event_rx;
    let local_peer_id = handle.local_peer_id;

    let (recent_events, runtime_store, extra_rooms) = match &config.data_dir {
        Some(dir) => {
            std::fs::create_dir_all(dir)?;
            let db_path = dir.join("relay.db");
            let store = Store::open(&db_path)?;
            store.join_room(&config.room_id)?;
            let events = store.recent_events(&config.room_id, 50)?;
            let joined = store.joined_rooms()?;
            let extra: Vec<String> = joined
                .into_iter()
                .filter(|r| r != &config.room_id)
                .collect();
            // Open a second connection for runtime room-membership ops.
            let runtime_store = Store::open(&db_path)?;
            // Move the first connection into the event-persistence task.
            let mut event_rx = event_rx;
            tokio::spawn(async move {
                while let Some(event) = event_rx.recv().await {
                    if let Err(e) = store.insert_event(&event) {
                        warn!("failed to persist event: {e}");
                    }
                }
            });
            (events, Some(runtime_store), extra)
        }
        None => {
            drop(event_rx);
            (vec![], None, vec![])
        }
    };

    // Restore subscriptions for rooms previously joined.
    let mut joined_rooms = HashSet::new();
    joined_rooms.insert(active_room.clone());
    for room_id in &extra_rooms {
        if let Err(e) = sender.join_room(room_id.clone()).await {
            warn!(room_id, %e, "failed to restore room subscription");
        } else {
            joined_rooms.insert(room_id.clone());
        }
    }

    Ok(AppRuntime {
        status_rx,
        log_rx,
        message_rx,
        pubkey,
        recent_events,
        local_peer_id,
        active_room,
        joined_rooms,
        sender,
        store: runtime_store,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_publish_is_not_persisted() {
        let dir = unique_test_dir("failed-publish");
        let runtime = start(AppConfig {
            nickname: "solo".to_owned(),
            listen_port: 0,
            room_id: "#global".to_owned(),
            data_dir: Some(dir.clone()),
            dial_addresses: Vec::new(),
            ..Default::default()
        })
        .await
        .unwrap();

        let send_result = runtime.send_message("no peers".to_owned()).await.unwrap();
        assert!(matches!(send_result, SendOutcome::Failed { .. }));

        tokio::time::sleep(Duration::from_millis(250)).await;

        let store = Store::open(&dir.join("relay.db")).unwrap();
        assert!(
            store.recent_events("#global", 10).unwrap().is_empty(),
            "failed publish should not be stored as a sent event"
        );
    }

    fn unique_test_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock before unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "relay-app-services-{label}-{}-{nanos}",
            std::process::id()
        ))
    }
}
