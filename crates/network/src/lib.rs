use relay_core_model::{ConnectionMode, NetworkEvent, NetworkEventDetail, NetworkStatus};
use tokio::{
    sync::{mpsc, watch},
    time::{Duration, sleep},
};
use tracing::debug;

#[derive(Debug, Clone)]
pub struct NetworkConfig {
    pub nickname: String,
    pub relay_enabled: bool,
    pub rendezvous_nodes: Vec<String>,
    pub room_id: String,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            nickname: "guest".to_owned(),
            relay_enabled: false,
            rendezvous_nodes: vec!["relay://local-vps/rendezvous".to_owned()],
            room_id: "chat/global/v1".to_owned(),
        }
    }
}

pub struct NetworkChannels {
    pub status_rx: watch::Receiver<NetworkStatus>,
    pub log_rx: mpsc::Receiver<NetworkEvent>,
}

pub fn spawn_mock_node(config: NetworkConfig) -> NetworkChannels {
    let initial_status = NetworkStatus {
        relay_enabled: config.relay_enabled,
        rendezvous_nodes: config.rendezvous_nodes.clone(),
        connection_mode: ConnectionMode::Offline,
        connected_peers: 0,
    };

    let (status_tx, status_rx) = watch::channel(initial_status);
    let (log_tx, log_rx) = mpsc::channel(64);

    tokio::spawn(async move {
        let peer_id = "peer-demo-001".to_owned();
        let relay_node = config.rendezvous_nodes.first().cloned();
        let mut sequence = 0_u64;

        let mut emit = |detail: NetworkEventDetail| {
            sequence += 1;
            NetworkEvent { sequence, detail }
        };

        send_event(
            &log_tx,
            emit(NetworkEventDetail::NodeStarted {
                nickname: config.nickname.clone(),
            }),
        )
        .await;
        send_event(
            &log_tx,
            emit(NetworkEventDetail::ConnectionModeChanged {
                mode: ConnectionMode::Offline,
            }),
        )
        .await;
        sleep(Duration::from_millis(250)).await;

        send_event(
            &log_tx,
            emit(NetworkEventDetail::PeerDiscovered {
                peer_id: peer_id.clone(),
            }),
        )
        .await;
        sleep(Duration::from_millis(250)).await;

        send_event(
            &log_tx,
            emit(NetworkEventDetail::DialStarted {
                peer_id: peer_id.clone(),
            }),
        )
        .await;
        sleep(Duration::from_millis(300)).await;

        if config.relay_enabled {
            send_event(
                &log_tx,
                emit(NetworkEventDetail::DialFailed {
                    peer_id: peer_id.clone(),
                    reason: "demo direct path blocked; relay fallback engaged".to_owned(),
                }),
            )
            .await;
            sleep(Duration::from_millis(200)).await;

            send_event(
                &log_tx,
                emit(NetworkEventDetail::RelayReservation {
                    active: true,
                    node: relay_node.clone(),
                }),
            )
            .await;

            let _ = status_tx.send(NetworkStatus {
                relay_enabled: true,
                rendezvous_nodes: config.rendezvous_nodes.clone(),
                connection_mode: ConnectionMode::Relayed,
                connected_peers: 1,
            });

            send_event(
                &log_tx,
                emit(NetworkEventDetail::ConnectionModeChanged {
                    mode: ConnectionMode::Relayed,
                }),
            )
            .await;
        } else {
            send_event(
                &log_tx,
                emit(NetworkEventDetail::IdentifyCompleted {
                    peer_id: peer_id.clone(),
                }),
            )
            .await;
            sleep(Duration::from_millis(200)).await;

            send_event(
                &log_tx,
                emit(NetworkEventDetail::HolePunchResult {
                    peer_id: peer_id.clone(),
                    success: true,
                }),
            )
            .await;

            let _ = status_tx.send(NetworkStatus {
                relay_enabled: false,
                rendezvous_nodes: config.rendezvous_nodes.clone(),
                connection_mode: ConnectionMode::Direct,
                connected_peers: 1,
            });

            send_event(
                &log_tx,
                emit(NetworkEventDetail::ConnectionModeChanged {
                    mode: ConnectionMode::Direct,
                }),
            )
            .await;
        }

        sleep(Duration::from_millis(200)).await;
        send_event(
            &log_tx,
            emit(NetworkEventDetail::RoomSubscriptionChanged {
                room_id: config.room_id,
                subscribed: true,
            }),
        )
        .await;

        debug!("mock network script completed");
    });

    NetworkChannels { status_rx, log_rx }
}

async fn send_event(log_tx: &mpsc::Sender<NetworkEvent>, event: NetworkEvent) {
    let _ = log_tx.send(event).await;
}
