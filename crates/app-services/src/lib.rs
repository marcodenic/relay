use anyhow::Result;
use relay_core_model::{NetworkEvent, NetworkStatus, RoomMessage};
use relay_network::{NetworkConfig, spawn_node};
use tokio::sync::{mpsc, watch};

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub nickname: String,
    pub listen_port: u16,
    pub room_id: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            nickname: "guest".to_owned(),
            listen_port: 0,
            room_id: "chat/global/v1".to_owned(),
        }
    }
}

pub struct AppRuntime {
    pub status_rx: watch::Receiver<NetworkStatus>,
    pub log_rx: mpsc::Receiver<NetworkEvent>,
    pub message_tx: mpsc::Sender<String>,
    pub message_rx: mpsc::Receiver<RoomMessage>,
}

pub fn start(config: AppConfig) -> Result<AppRuntime> {
    let handle = spawn_node(NetworkConfig {
        nickname: config.nickname,
        listen_port: config.listen_port,
        room_topic: config.room_id,
    })?;

    Ok(AppRuntime {
        status_rx: handle.status_rx,
        log_rx: handle.log_rx,
        message_tx: handle.message_tx,
        message_rx: handle.message_rx,
    })
}
