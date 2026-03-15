use std::collections::BTreeSet;

use relay_core_model::{ChatEvent, EventKind};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessMode {
    Public,
    Private,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomState {
    pub owner: Option<Vec<u8>>,
    pub ops: BTreeSet<Vec<u8>>,
    pub banned: BTreeSet<Vec<u8>>,
    pub title: Option<String>,
    pub key_version: u32,
    pub access_mode: AccessMode,
}

impl Default for RoomState {
    fn default() -> Self {
        Self {
            owner: None,
            ops: BTreeSet::new(),
            banned: BTreeSet::new(),
            title: None,
            key_version: 1,
            access_mode: AccessMode::Public,
        }
    }
}

impl RoomState {
    pub fn apply(&mut self, event: &ChatEvent) -> Result<(), ReductionError> {
        match event.kind {
            EventKind::RoomCreate => {
                if self.owner.is_some() {
                    return Err(ReductionError::OwnerAlreadySet);
                }

                self.owner = Some(event.author_pubkey.clone());
            }
            EventKind::GrantOp => {
                self.ops.insert(body_as_bytes(event)?);
            }
            EventKind::RevokeOp => {
                self.ops.remove(&body_as_bytes(event)?);
            }
            EventKind::Ban => {
                self.banned.insert(body_as_bytes(event)?);
            }
            EventKind::Unban => {
                self.banned.remove(&body_as_bytes(event)?);
            }
            EventKind::RoomMetaUpdate => {
                self.title = Some(body_as_text(event)?);
            }
            _ => {}
        }

        Ok(())
    }
}

fn body_as_text(event: &ChatEvent) -> Result<String, ReductionError> {
    String::from_utf8(event.body.clone()).map_err(|_| ReductionError::InvalidUtf8Body)
}

fn body_as_bytes(event: &ChatEvent) -> Result<Vec<u8>, ReductionError> {
    if event.body.is_empty() {
        return Err(ReductionError::EmptyBody);
    }

    Ok(event.body.clone())
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ReductionError {
    #[error("room owner is already set")]
    OwnerAlreadySet,
    #[error("event body was empty")]
    EmptyBody,
    #[error("event body was not valid utf-8")]
    InvalidUtf8Body,
}

#[cfg(test)]
mod tests {
    use relay_core_model::{ChatEvent, EventKind};

    use super::RoomState;

    fn event(kind: EventKind, author_pubkey: &[u8], body: &[u8]) -> ChatEvent {
        ChatEvent {
            event_id: "evt-1".to_owned(),
            room_id: "#global".to_owned(),
            author_pubkey: author_pubkey.to_vec(),
            nickname: "tester".to_owned(),
            seq: 1,
            lamport_ts: 1,
            kind,
            body: body.to_vec(),
            signature: vec![7, 8, 9],
        }
    }

    #[test]
    fn room_create_sets_owner() {
        let mut state = RoomState::default();

        state
            .apply(&event(EventKind::RoomCreate, b"owner", b""))
            .unwrap();

        assert_eq!(state.owner, Some(b"owner".to_vec()));
    }

    #[test]
    fn grant_op_adds_operator() {
        let mut state = RoomState::default();

        state
            .apply(&event(EventKind::GrantOp, b"owner", b"alice"))
            .unwrap();

        assert!(state.ops.contains(b"alice".as_slice()));
    }

    #[test]
    fn revoke_op_removes_operator() {
        let mut state = RoomState::default();

        state
            .apply(&event(EventKind::GrantOp, b"owner", b"alice"))
            .unwrap();
        state
            .apply(&event(EventKind::RevokeOp, b"owner", b"alice"))
            .unwrap();

        assert!(!state.ops.contains(b"alice".as_slice()));
    }

    #[test]
    fn ban_and_unban_updates_banned_set() {
        let mut state = RoomState::default();

        state
            .apply(&event(EventKind::Ban, b"owner", b"bob"))
            .unwrap();
        assert!(state.banned.contains(b"bob".as_slice()));

        state
            .apply(&event(EventKind::Unban, b"owner", b"bob"))
            .unwrap();
        assert!(!state.banned.contains(b"bob".as_slice()));
    }

    #[test]
    fn room_meta_update_sets_title() {
        let mut state = RoomState::default();

        state
            .apply(&event(EventKind::RoomMetaUpdate, b"owner", b"General"))
            .unwrap();

        assert_eq!(state.title.as_deref(), Some("General"));
    }
}
