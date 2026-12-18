pub mod hosted;

use std::collections::HashSet;

use anyhow::Result;
use relay_core_model::{ChatEvent, NetworkEvent, NetworkStatus, RoomMessage, SendOutcome};
pub use relay_network::NetworkConfig as AppConfig;
use relay_network::{NetworkSender, spawn_node};
use relay_storage::Store;
use tokio::sync::{mpsc, watch};
use tracing::warn;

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
    let active_room = config.room_topic.clone();
    let data_dir = config.data_dir.clone();
    let handle = spawn_node(config)?;
    let mut joined_rooms = HashSet::from([active_room.clone()]);
    let mut recent_events = Vec::new();
    let mut runtime_store = None;
    if let Some(dir) = data_dir {
        let path = dir.join("relay.db");
        let store = Store::open(&path)?;
        store.join_room(&active_room)?;
        recent_events = store.recent_events(&active_room, 50)?;
        for room in store.joined_rooms()? {
            if room != active_room {
                match handle.sender.join_room(room.clone()).await {
                    Ok(()) => {
                        joined_rooms.insert(room);
                    }
                    Err(e) => warn!(room, %e, "failed to restore room subscription"),
                }
            }
        }
        // Keep the writer on its own connection.
        runtime_store = Some(Store::open(&path)?);
        let mut events = handle.event_rx;
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if let Err(e) = store.insert_event(&event) {
                    warn!("failed to persist event: {e}");
                }
            }
        });
    }

    Ok(AppRuntime {
        status_rx: handle.status_rx,
        log_rx: handle.log_rx,
        message_rx: handle.message_rx,
        pubkey: handle.pubkey,
        recent_events,
        local_peer_id: handle.local_peer_id,
        active_room,
        joined_rooms,
        sender: handle.sender,
        store: runtime_store,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_publish_is_not_persisted() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        let runtime = start(AppConfig {
            nickname: "solo".to_owned(),
            data_dir: Some(dir.clone()),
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
}
