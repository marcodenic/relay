pub const SQLITE_SCHEMA: &str = r#"
CREATE TABLE identities (
    id INTEGER PRIMARY KEY,
    pubkey BLOB NOT NULL,
    private_key_encrypted BLOB NOT NULL,
    nickname TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE rooms (
    room_id TEXT PRIMARY KEY,
    slug TEXT,
    display_name TEXT NOT NULL,
    topic TEXT,
    visibility TEXT NOT NULL,
    key_version INTEGER NOT NULL DEFAULT 1,
    created_by BLOB NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE room_membership (
    room_id TEXT NOT NULL,
    joined_at TEXT NOT NULL,
    last_cursor TEXT,
    is_favorite INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE events (
    event_id TEXT PRIMARY KEY,
    room_id TEXT NOT NULL,
    author_pubkey BLOB NOT NULL,
    seq INTEGER NOT NULL,
    lamport_ts INTEGER NOT NULL,
    kind TEXT NOT NULL,
    body_blob BLOB NOT NULL,
    is_encrypted INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE room_state_snapshots (
    room_id TEXT PRIMARY KEY,
    snapshot_json TEXT NOT NULL,
    applied_event_id TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE known_peers (
    peer_id TEXT PRIMARY KEY,
    addresses_json TEXT NOT NULL,
    last_seen TEXT,
    trust_level TEXT NOT NULL DEFAULT 'unknown'
);

CREATE TABLE blocks (
    subject_pubkey BLOB NOT NULL,
    scope TEXT NOT NULL
);
"#;

pub fn sqlite_schema() -> &'static str {
    SQLITE_SCHEMA
}
