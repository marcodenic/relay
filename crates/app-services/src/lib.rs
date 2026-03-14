use anyhow::Result;
use relay_core_model::{NetworkEvent, NetworkStatus};
use relay_network::{NetworkConfig, spawn_mock_node};
use tokio::sync::{mpsc, watch};

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub nickname: String,
    pub relay_enabled: bool,
    pub rendezvous_nodes: Vec<String>,
    pub room_id: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            nickname: "guest".to_owned(),
            relay_enabled: false,
            rendezvous_nodes: vec!["relay://local-vps/rendezvous".to_owned()],
            room_id: "chat/global/v1".to_owned(),
        }
    }
}

pub struct AppRuntime {
    pub status_rx: watch::Receiver<NetworkStatus>,
    pub log_rx: mpsc::Receiver<NetworkEvent>,
}

pub fn start(config: AppConfig) -> Result<AppRuntime> {
    let channels = spawn_mock_node(NetworkConfig {
        nickname: config.nickname,
        relay_enabled: config.relay_enabled,
        rendezvous_nodes: config.rendezvous_nodes,
        room_id: config.room_id,
    });

    Ok(AppRuntime {
        status_rx: channels.status_rx,
        log_rx: channels.log_rx,
    })
}
