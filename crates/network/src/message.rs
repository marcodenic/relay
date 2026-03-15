use relay_core_model::{ChatEvent, EventKind, RoomMessage, SendOutcome};
use relay_crypto::{Identity, verify};
use tokio::sync::oneshot;

pub(crate) fn verify_chat_event(event: &ChatEvent) -> bool {
    let data = event.signable_bytes();
    verify(&event.author_pubkey, &data, &event.signature).is_ok()
}

pub(crate) fn decode_room_message(
    source_peer_id: String,
    chat_event: ChatEvent,
) -> Option<RoomMessage> {
    if chat_event.kind != EventKind::Message {
        return None;
    }

    let nickname = if chat_event.nickname.is_empty() {
        short_hex(&chat_event.author_pubkey)
    } else {
        chat_event.nickname.clone()
    };

    Some(RoomMessage {
        peer_id: source_peer_id,
        nickname,
        room_id: chat_event.room_id,
        content: String::from_utf8_lossy(&chat_event.body).to_string(),
    })
}

pub(crate) fn build_chat_event(
    identity: &Identity,
    nickname: &str,
    room_id: &str,
    seq: u64,
    lamport_ts: u64,
    text: String,
) -> ChatEvent {
    let mut chat_event = ChatEvent {
        event_id: format!("{}-{seq}", short_hex(&identity.pubkey_bytes())),
        room_id: room_id.to_owned(),
        author_pubkey: identity.pubkey_bytes(),
        nickname: nickname.to_owned(),
        seq,
        lamport_ts,
        kind: EventKind::Message,
        body: text.into_bytes(),
        signature: Vec::new(),
    };
    let data = chat_event.signable_bytes();
    chat_event.signature = identity.sign(&data);
    chat_event
}

pub(crate) fn publish_outbound_message(
    identity: &Identity,
    nickname: &str,
    room_id: &str,
    seq: u64,
    lamport_ts: u64,
    text: String,
    mut publish: impl FnMut(&ChatEvent) -> Result<(), String>,
) -> (SendOutcome, Option<ChatEvent>) {
    let chat_event = build_chat_event(identity, nickname, room_id, seq, lamport_ts, text);

    match publish(&chat_event) {
        Ok(()) => (
            SendOutcome::Published {
                room_id: chat_event.room_id.clone(),
                event_id: chat_event.event_id.clone(),
                seq: chat_event.seq,
                lamport_ts: chat_event.lamport_ts,
            },
            Some(chat_event),
        ),
        Err(reason) => (
            SendOutcome::Failed {
                room_id: chat_event.room_id.clone(),
                reason,
            },
            None,
        ),
    }
}

pub(crate) fn reply_with_send_outcome(
    result_tx: Option<oneshot::Sender<SendOutcome>>,
    outcome: SendOutcome,
) {
    if let Some(result_tx) = result_tx {
        let _ = result_tx.send(outcome);
    }
}

pub fn short_hex(pubkey: &[u8]) -> String {
    pubkey.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_crypto::Identity;

    #[test]
    fn signable_bytes_ignore_signature_field() {
        let identity = Identity::generate();
        let mut event = build_chat_event(&identity, "alice", "#global", 1, 1, "hello".to_owned());
        let first = event.signable_bytes();

        event.signature = vec![1, 2, 3, 4];
        let second = event.signable_bytes();

        assert_eq!(first, second);
    }

    #[test]
    fn built_event_verifies_and_uses_nickname() {
        let identity = Identity::generate();
        let event = build_chat_event(&identity, "alice", "#global", 1, 1, "hello".to_owned());

        assert!(verify_chat_event(&event));

        let room_message = decode_room_message("peer-1".to_owned(), event).unwrap();
        assert_eq!(room_message.nickname, "alice");
        assert_eq!(room_message.content, "hello");
    }

    #[test]
    fn empty_nickname_falls_back_to_hex() {
        let identity = Identity::generate();
        let pubkey = identity.pubkey_bytes();
        let event = build_chat_event(&identity, "", "#global", 1, 1, "hello".to_owned());

        let room_message = decode_room_message("peer-1".to_owned(), event).unwrap();
        assert_eq!(room_message.nickname, short_hex(&pubkey));
    }

    #[test]
    fn tampered_event_fails_verification() {
        let identity = Identity::generate();
        let mut event = build_chat_event(&identity, "alice", "#global", 1, 1, "hello".to_owned());
        event.body = b"hacked".to_vec();

        assert!(!verify_chat_event(&event));
    }
}
