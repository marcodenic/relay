pub mod inbox;

use std::path::Path;

use relay_core_model::{ChatEvent, EventKind};
use rusqlite::{Connection, params};
use thiserror::Error;

// ---------------------------------------------------------------------------
// Schema
// ---------------------------------------------------------------------------

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    event_id      TEXT PRIMARY KEY,
    room_id       TEXT NOT NULL,
    author_pubkey BLOB NOT NULL,
    nickname      TEXT NOT NULL DEFAULT '',
    seq           INTEGER NOT NULL,
    lamport_ts    INTEGER NOT NULL,
    kind          TEXT NOT NULL,
    body          BLOB NOT NULL,
    signature     BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_events_room_lamport
    ON events (room_id, lamport_ts, seq);

CREATE TABLE IF NOT EXISTS room_membership (
    room_id   TEXT PRIMARY KEY,
    joined_at TEXT NOT NULL DEFAULT (datetime('now'))
);
";

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

pub struct Store {
    conn: Connection,
}

impl Store {
    /// Open (or create) a database at `path` and ensure the schema exists.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    #[cfg(test)]
    fn open_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// Insert a `ChatEvent`, ignoring duplicates by `event_id`.
    pub fn insert_event(&self, event: &ChatEvent) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO events
                 (event_id, room_id, author_pubkey, nickname, seq, lamport_ts, kind, body, signature)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                event.event_id,
                event.room_id,
                event.author_pubkey,
                event.nickname,
                event.seq as i64,
                event.lamport_ts as i64,
                kind_to_str(&event.kind),
                event.body,
                event.signature,
            ],
        )?;
        Ok(())
    }

    /// Return the most recent `limit` events for a room, ordered oldest-first.
    pub fn recent_events(&self, room_id: &str, limit: usize) -> Result<Vec<ChatEvent>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT event_id, room_id, author_pubkey, nickname, seq, lamport_ts,
                    kind, body, signature
             FROM (
                 SELECT * FROM events
                 WHERE room_id = ?1
                 ORDER BY lamport_ts DESC, seq DESC, event_id DESC
                 LIMIT ?2
             )
             ORDER BY lamport_ts ASC, seq ASC, event_id ASC",
        )?;

        let rows = stmt.query_map(params![room_id, limit as i64], |row| {
            let kind_str: String = row.get(6)?;
            Ok(ChatEvent {
                event_id: row.get(0)?,
                room_id: row.get(1)?,
                author_pubkey: row.get(2)?,
                nickname: row.get(3)?,
                seq: row.get::<_, i64>(4)? as u64,
                lamport_ts: row.get::<_, i64>(5)? as u64,
                kind: str_to_kind(&kind_str),
                body: row.get(7)?,
                signature: row.get(8)?,
            })
        })?;

        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Record that we have joined a room (idempotent).
    pub fn join_room(&self, room_id: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO room_membership (room_id) VALUES (?1)",
            params![room_id],
        )?;
        Ok(())
    }

    /// Remove a room from the membership table.
    pub fn leave_room(&self, room_id: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM room_membership WHERE room_id = ?1",
            params![room_id],
        )?;
        Ok(())
    }

    /// List all rooms the local peer has joined.
    pub fn joined_rooms(&self) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT room_id FROM room_membership ORDER BY joined_at")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

// ---------------------------------------------------------------------------
// EventKind ↔ string helpers
// ---------------------------------------------------------------------------

fn kind_to_str(kind: &EventKind) -> &'static str {
    match kind {
        EventKind::Message => "Message",
        EventKind::Join => "Join",
        EventKind::Leave => "Leave",
        EventKind::NickUpdate => "NickUpdate",
        EventKind::RoomCreate => "RoomCreate",
        EventKind::RoomMetaUpdate => "RoomMetaUpdate",
        EventKind::GrantOp => "GrantOp",
        EventKind::RevokeOp => "RevokeOp",
        EventKind::Ban => "Ban",
        EventKind::Unban => "Unban",
        EventKind::HistoryRequest => "HistoryRequest",
        EventKind::HistoryOffer => "HistoryOffer",
    }
}

fn str_to_kind(s: &str) -> EventKind {
    match s {
        "Join" => EventKind::Join,
        "Leave" => EventKind::Leave,
        "NickUpdate" => EventKind::NickUpdate,
        "RoomCreate" => EventKind::RoomCreate,
        "RoomMetaUpdate" => EventKind::RoomMetaUpdate,
        "GrantOp" => EventKind::GrantOp,
        "RevokeOp" => EventKind::RevokeOp,
        "Ban" => EventKind::Ban,
        "Unban" => EventKind::Unban,
        "HistoryRequest" => EventKind::HistoryRequest,
        "HistoryOffer" => EventKind::HistoryOffer,
        _ => EventKind::Message,
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn test_event(id: &str, room: &str, seq: u64, lamport: u64, body: &str) -> ChatEvent {
        ChatEvent {
            event_id: id.to_owned(),
            room_id: room.to_owned(),
            author_pubkey: vec![1, 2, 3, 4],
            nickname: "tester".to_owned(),
            seq,
            lamport_ts: lamport,
            kind: EventKind::Message,
            body: body.as_bytes().to_vec(),
            signature: vec![5, 6, 7, 8],
        }
    }

    #[test]
    fn insert_and_query_event() {
        let store = Store::open_memory().unwrap();
        let event = test_event("e1", "room-a", 1, 1, "hello");
        store.insert_event(&event).unwrap();

        let events = store.recent_events("room-a", 10).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_id, "e1");
        assert_eq!(events[0].body, b"hello");
        assert_eq!(events[0].kind, EventKind::Message);
    }

    #[test]
    fn dedup_by_event_id() {
        let store = Store::open_memory().unwrap();
        let event = test_event("e1", "room-a", 1, 1, "hello");
        store.insert_event(&event).unwrap();
        store.insert_event(&event).unwrap();

        let events = store.recent_events("room-a", 10).unwrap();
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn recent_events_returns_latest_in_order() {
        let store = Store::open_memory().unwrap();
        for i in 1u64..=20 {
            store
                .insert_event(&test_event(
                    &format!("e{i}"),
                    "room-a",
                    i,
                    i,
                    &format!("msg {i}"),
                ))
                .unwrap();
        }

        let events = store.recent_events("room-a", 5).unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(events[0].event_id, "e16");
        assert_eq!(events[4].event_id, "e20");
    }

    #[test]
    fn room_membership_roundtrip() {
        let store = Store::open_memory().unwrap();
        assert!(store.joined_rooms().unwrap().is_empty());

        store.join_room("room-a").unwrap();
        store.join_room("room-b").unwrap();
        store.join_room("room-a").unwrap(); // duplicate

        let rooms = store.joined_rooms().unwrap();
        assert_eq!(rooms.len(), 2);
        assert!(rooms.contains(&"room-a".to_owned()));
        assert!(rooms.contains(&"room-b".to_owned()));
    }

    #[test]
    fn leave_room_removes_membership() {
        let store = Store::open_memory().unwrap();
        store.join_room("room-a").unwrap();
        store.join_room("room-b").unwrap();
        assert_eq!(store.joined_rooms().unwrap().len(), 2);

        store.leave_room("room-a").unwrap();
        let rooms = store.joined_rooms().unwrap();
        assert_eq!(rooms.len(), 1);
        assert!(rooms.contains(&"room-b".to_owned()));

        // leaving an unknown room is a no-op
        store.leave_room("room-c").unwrap();
        assert_eq!(store.joined_rooms().unwrap().len(), 1);
    }

    #[test]
    fn events_filtered_by_room() {
        let store = Store::open_memory().unwrap();
        store
            .insert_event(&test_event("e1", "room-a", 1, 1, "a"))
            .unwrap();
        store
            .insert_event(&test_event("e2", "room-b", 1, 1, "b"))
            .unwrap();

        assert_eq!(store.recent_events("room-a", 10).unwrap().len(), 1);
        assert_eq!(store.recent_events("room-b", 10).unwrap().len(), 1);
        assert_eq!(store.recent_events("room-c", 10).unwrap().len(), 0);
    }

    #[test]
    fn history_breaks_clock_ties_by_event_id_before_truncating() {
        let store = Store::open_memory().unwrap();
        for id in ["b", "a", "c"] {
            store
                .insert_event(&test_event(id, "room", 1, 1, "test"))
                .unwrap();
        }
        let events = store.recent_events("room", 2).unwrap();
        assert_eq!(
            events
                .iter()
                .map(|e| e.event_id.as_str())
                .collect::<Vec<_>>(),
            ["b", "c"]
        );
    }

    #[test]
    fn all_event_kinds_roundtrip() {
        let store = Store::open_memory().unwrap();
        let kinds = [
            EventKind::Message,
            EventKind::Join,
            EventKind::Leave,
            EventKind::NickUpdate,
            EventKind::RoomCreate,
            EventKind::RoomMetaUpdate,
            EventKind::GrantOp,
            EventKind::RevokeOp,
            EventKind::Ban,
            EventKind::Unban,
            EventKind::HistoryRequest,
            EventKind::HistoryOffer,
        ];
        for (i, kind) in kinds.iter().enumerate() {
            let mut event = test_event(&format!("e{i}"), "room-a", i as u64, i as u64, "x");
            event.kind = kind.clone();
            store.insert_event(&event).unwrap();
        }

        let events = store.recent_events("room-a", 20).unwrap();
        assert_eq!(events.len(), 12);
        for (stored, expected) in events.iter().zip(kinds.iter()) {
            assert_eq!(&stored.kind, expected);
        }
    }
}
