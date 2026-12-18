use libp2p::gossipsub::{Behaviour, IdentTopic};
use relay_core_model::{NetworkEvent, NetworkEventDetail};
use std::collections::HashMap;
use tokio::sync::mpsc;

use crate::{NetworkCommand, event_loop::next_event};

pub(super) async fn handle_command(
    command: NetworkCommand,
    topics: &mut HashMap<String, IdentTopic>,
    gossip: &mut Behaviour,
    log: &mpsc::Sender<NetworkEvent>,
) {
    let (room_id, subscribed) = match command {
        NetworkCommand::JoinRoom { room_id, result_tx } => {
            if !topics.contains_key(&room_id) {
                let topic = IdentTopic::new(&room_id);
                if let Err(err) = gossip.subscribe(&topic) {
                    let _ = result_tx.send(Err(err.to_string()));
                    return;
                }
                topics.insert(room_id.clone(), topic);
            }
            let _ = result_tx.send(Ok(()));
            (room_id, true)
        }
        NetworkCommand::LeaveRoom { room_id, result_tx } => {
            let Some(topic) = topics.get(&room_id) else {
                let _ = result_tx.send(Ok(()));
                return;
            };
            if let Err(err) = gossip.unsubscribe(topic) {
                let _ = result_tx.send(Err(err.to_string()));
                return;
            }
            topics.remove(&room_id);
            let _ = result_tx.send(Ok(()));
            (room_id, false)
        }
    };
    let _ = log
        .send(next_event(NetworkEventDetail::RoomSubscriptionChanged {
            room_id,
            subscribed,
        }))
        .await;
}
