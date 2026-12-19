//! A mailbox cursor orders committed events independently of the sender's clock.
pub mod preview;
use super::{Store, StoreError};
use relay_core_model::ChatEvent;
use rusqlite::{OptionalExtension, params};
use std::{
    collections::{BTreeSet, HashSet},
    path::Path,
};
use thiserror::Error;

pub struct Inbox(Store);

pub struct DailyUsage {
    pub day: String,
    pub registrations: i64,
    pub connections: i64,
    pub messages: i64,
}

/// Read totals without acquiring the server lock or creating a new database.
pub fn daily_usage(path: &Path) -> Result<Vec<DailyUsage>, InboxError> {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = db.prepare(
        "SELECT day, registrations, connections, messages FROM daily_usage ORDER BY day DESC",
    )?;
    let rows = query.query_map([], |row| {
        Ok(DailyUsage {
            day: row.get(0)?,
            registrations: row.get(1)?,
            connections: row.get(2)?,
            messages: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Private server-side state for one leased nickname. Never returned by the API.
pub struct Account {
    pub name: String,
    pub seed: [u8; 32],
    pub digest: [u8; 32],
    pub expires: i64,
}

#[derive(Debug, Error)]
pub enum InboxError {
    #[error("unknown reply target")]
    InvalidReply,
    #[error("idempotency key already used with different content")]
    Conflict,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

pub struct Delivery {
    pub id: i64,
    pub event_id: String,
    pub sender: String,
    pub channel: Option<String>,
    pub sender_key: Vec<u8>,
    pub body: Vec<u8>,
    pub reply_to: Option<i64>,
}

impl Inbox {
    pub fn open(path: &Path) -> Result<Self, InboxError> {
        let store = Store::open(path)?;
        store.conn.execute_batch(
            "
        PRAGMA foreign_keys=ON;
        -- Bound the test inbox to 64 MiB at SQLite's default 4 KiB page size.
        PRAGMA max_page_count=16384;
        CREATE TABLE IF NOT EXISTS accounts (
            name TEXT PRIMARY KEY COLLATE NOCASE,
            seed BLOB NOT NULL,
            digest BLOB NOT NULL UNIQUE,
            expires INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS deliveries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            event_id TEXT UNIQUE NOT NULL REFERENCES events(event_id),
            sender BLOB NOT NULL,
            recipient BLOB NOT NULL,
            reply_to INTEGER REFERENCES deliveries(id) ON DELETE SET NULL,
            retry_key TEXT,
            UNIQUE(sender, retry_key)
        );
        -- Count committed inserts only. Retries, renames and replays don't insert.
        CREATE TABLE IF NOT EXISTS daily_usage (
            day TEXT PRIMARY KEY NOT NULL DEFAULT (date('now')),
            registrations INTEGER NOT NULL DEFAULT 0,
            connections INTEGER NOT NULL DEFAULT 0,
            messages INTEGER NOT NULL DEFAULT 0
        );
        CREATE TRIGGER IF NOT EXISTS count_registration AFTER INSERT ON accounts BEGIN
            INSERT INTO daily_usage(registrations) VALUES (1)
            ON CONFLICT(day) DO UPDATE SET registrations=registrations+1;
        END;
        CREATE TRIGGER IF NOT EXISTS count_message AFTER INSERT ON deliveries BEGIN
            INSERT INTO daily_usage(messages) VALUES (1)
            ON CONFLICT(day) DO UPDATE SET messages=messages+1;
        END;
        CREATE TABLE IF NOT EXISTS channel_members (
            channel TEXT NOT NULL,
            member BLOB NOT NULL,
            since INTEGER NOT NULL,
            PRIMARY KEY(channel, member)
        );
        -- Channels use an empty recipient instead of a 32-byte DM key.
        CREATE VIEW IF NOT EXISTS channel_messages AS
            SELECT id, room_id AS channel, sender FROM deliveries
            JOIN events USING(event_id) WHERE recipient=X'';
        CREATE INDEX IF NOT EXISTS replies ON deliveries(reply_to);
        CREATE INDEX IF NOT EXISTS inbox_by_recipient ON deliveries(recipient, id);
        ",
        )?;
        preview::setup(&store.conn)?;
        Ok(Self(store))
    }

    pub fn record_connection(&self) -> Result<(), InboxError> {
        self.0.conn.execute(
            "INSERT INTO daily_usage(connections) VALUES (1)
             ON CONFLICT(day) DO UPDATE SET connections=connections+1",
            [],
        )?;
        Ok(())
    }

    pub fn accounts(&self) -> Result<Vec<Account>, InboxError> {
        let mut q = self
            .0
            .conn
            .prepare("SELECT name, seed, digest, expires FROM accounts")?;
        let rows = q.query_map([], |r| {
            Ok(Account {
                name: r.get(0)?,
                seed: r.get(1)?,
                digest: r.get(2)?,
                expires: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn register(&self, account: &Account) -> Result<(), InboxError> {
        self.0.conn.execute(
            "INSERT INTO accounts(name,seed,digest,expires) VALUES (?1,?2,?3,?4)",
            params![account.name, account.seed, account.digest, account.expires],
        )?;
        Ok(())
    }

    pub fn rotate(&self, old: &[u8], new: &[u8]) -> Result<(), InboxError> {
        self.0.conn.execute(
            "UPDATE accounts SET digest=?1 WHERE digest=?2",
            params![new, old],
        )?;
        Ok(())
    }

    pub fn rename(&self, digest: &[u8], name: &str) -> Result<(), InboxError> {
        self.0.conn.execute(
            "UPDATE accounts SET name=? WHERE digest=?",
            params![name, digest],
        )?;
        Ok(())
    }

    pub fn channels(&self) -> Result<Vec<(String, i64)>, InboxError> {
        let mut q = self
            .0
            .conn
            .prepare("SELECT channel, COUNT(*) FROM channel_members GROUP BY channel")?;
        Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    pub fn active_channels(
        &self,
        online: &HashSet<Vec<u8>>,
    ) -> Result<BTreeSet<String>, InboxError> {
        let mut q = self
            .0
            .conn
            .prepare("SELECT member, channel FROM channel_members")?;
        let mut rows = q.query([])?;
        let mut channels = BTreeSet::new();
        while let Some(row) = rows.next()? {
            if online.contains(&row.get::<_, Vec<u8>>(0)?) {
                channels.insert(row.get(1)?);
            }
        }
        Ok(channels)
    }

    pub fn members(&self, channel: &str) -> Result<HashSet<Vec<u8>>, InboxError> {
        let mut q = self
            .0
            .conn
            .prepare("SELECT member FROM channel_members WHERE channel=?")?;
        Ok(q.query_map([channel], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn joined(&self, member: &[u8]) -> Result<Vec<String>, InboxError> {
        let mut q = self
            .0
            .conn
            .prepare("SELECT channel FROM channel_members WHERE member=? ORDER BY channel")?;
        Ok(q.query_map([member], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn join(&self, member: &[u8], channel: &str) -> Result<(), InboxError> {
        self.0.conn.execute(
            "INSERT OR IGNORE INTO channel_members(channel, member, since)
             SELECT ?, ?, COALESCE(MAX(id),0) FROM deliveries",
            params![channel, member],
        )?;
        Ok(())
    }

    pub fn part(&mut self, member: &[u8], channel: &str) -> Result<(), InboxError> {
        let tx = self.0.conn.transaction()?;
        tx.execute(
            "DELETE FROM channel_members WHERE member=? AND channel=?",
            params![member, channel],
        )?;
        Self::prune(&tx)?;
        tx.commit()?;
        Ok(())
    }

    fn prune(tx: &rusqlite::Transaction<'_>) -> Result<(), InboxError> {
        tx.execute(
            "DELETE FROM deliveries WHERE id IN (
            SELECT id FROM channel_messages m WHERE NOT EXISTS (
                SELECT 1 FROM channel_members c WHERE c.channel=m.channel AND c.since<m.id
            ))",
            [],
        )?;
        tx.execute("DELETE FROM events WHERE NOT EXISTS (SELECT 1 FROM deliveries WHERE deliveries.event_id=events.event_id)",[])?;
        Ok(())
    }

    pub fn release(&mut self, digest: &[u8], recipient: &[u8]) -> Result<(), InboxError> {
        let tx = self.0.conn.transaction()?;
        tx.execute("DELETE FROM accounts WHERE digest=?1", [digest])?;
        tx.execute("DELETE FROM channel_members WHERE member=?", [recipient])?;
        tx.execute("DELETE FROM deliveries WHERE recipient=?1", [recipient])?;
        Self::prune(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn read(&self, recipient: &[u8], after: i64) -> Result<Vec<Delivery>, InboxError> {
        let mut query = self.0.conn.prepare(
            "SELECT id, event_id, nickname, body, reply_to, author_pubkey, room_id FROM deliveries
             JOIN events USING(event_id) WHERE id>?2 AND recipient IN (?1,X'')
             AND (recipient=?1 OR (sender<>?1 AND EXISTS (
                 SELECT 1 FROM channel_members c WHERE c.channel=room_id AND c.member=?1 AND id>c.since
             ))) ORDER BY id LIMIT 50",
        )?;
        let rows = query.query_map(params![recipient, after], |row| {
            Ok(Delivery {
                id: row.get(0)?,
                event_id: row.get(1)?,
                sender: row.get(2)?,
                body: row.get(3)?,
                reply_to: row.get(4)?,
                sender_key: row.get(5)?,
                channel: Some(row.get::<_, String>(6)?).filter(|r| r.starts_with('#')),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn deliver(
        &mut self,
        recipient: &[u8],
        reply_to: Option<i64>,
        retry_key: Option<&str>,
        event: &ChatEvent,
    ) -> Result<(i64, String), InboxError> {
        let tx = self.0.conn.unchecked_transaction()?;
        if let Some(key) = retry_key {
            let prior = tx.query_row(
                "SELECT id, event_id, body, reply_to, recipient, room_id FROM deliveries JOIN events USING(event_id)
                 WHERE sender=?1 AND retry_key=?2",
                params![event.author_pubkey,key],
                |r| Ok((r.get(0)?,r.get(1)?,r.get::<_,Vec<u8>>(2)?,r.get::<_,Option<i64>>(3)?,r.get::<_,Vec<u8>>(4)?,r.get::<_,String>(5)?)),
            ).optional()?;
            if let Some((id, event_id, body, reply, target, room)) = prior {
                if body != event.body
                    || reply_to != reply
                    || recipient != target
                    || room != event.room_id
                {
                    return Err(InboxError::Conflict);
                }
                return Ok((id, event_id));
            }
        }
        if let Some(id) = reply_to {
            let valid: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM deliveries JOIN events USING(event_id)
                 WHERE id=?1 AND room_id=?4 AND (
                    (recipient=?2 AND sender=?3) OR
                    (recipient=X'' AND sender<>?2 AND EXISTS(
                        SELECT 1 FROM channel_members WHERE channel=?4 AND member=?2 AND since<?1))))",
                params![id, event.author_pubkey,recipient,event.room_id],
                |r| r.get(0),
            )?;
            if !valid {
                return Err(InboxError::InvalidReply);
            }
        }
        self.0.insert_event(event)?;
        tx.execute(
            "INSERT INTO deliveries(event_id,recipient,reply_to,retry_key,sender) VALUES (?1,?2,?3,?4,?5)",
            params![event.event_id, recipient, reply_to, retry_key,event.author_pubkey],
        )?;
        let id = tx.last_insert_rowid();
        if recipient.is_empty() && event.room_id == preview::CHANNEL {
            tx.execute(
                "INSERT INTO preview_posts(delivery,posted) VALUES (?,unixepoch())",
                [id],
            )?;
        }
        tx.commit()?;
        Ok((id, event.event_id.clone()))
    }

    pub fn next_sequence(&self) -> Result<u64, InboxError> {
        Ok(self.0.conn.query_row(
            "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name='deliveries'),0)+1",
            [],
            |r| r.get::<_, i64>(0).map(|n| n as u64),
        )?)
    }
}
