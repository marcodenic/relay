//! Public projection of one channel. No separate copy of the text or sender.
use super::{Inbox, InboxError};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

pub const CHANNEL: &str = "#openagentry";

pub struct Post {
    pub id: i64,
    pub nick: String,
    pub body: String,
    pub time: Option<i64>,
}

pub struct Page {
    pub revision: i64,
    pub enabled: bool,
    pub posts: Vec<Post>,
}

pub(super) fn setup(db: &Connection) -> Result<(), InboxError> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS preview_settings (
            enabled INTEGER NOT NULL, revision INTEGER NOT NULL
         );
         INSERT INTO preview_settings SELECT 1,0 WHERE NOT EXISTS (SELECT 1 FROM preview_settings);
         CREATE TABLE IF NOT EXISTS preview_posts (
            post INTEGER PRIMARY KEY AUTOINCREMENT,
            delivery INTEGER UNIQUE NOT NULL REFERENCES deliveries(id) ON DELETE CASCADE,
            posted INTEGER,
            hidden INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS preview_trims (
            post INTEGER PRIMARY KEY REFERENCES preview_posts(post) ON DELETE CASCADE,
            keep_chars INTEGER NOT NULL CHECK(keep_chars>0)
         );
         CREATE TRIGGER IF NOT EXISTS preview_pruned AFTER DELETE ON preview_posts BEGIN
            UPDATE preview_settings SET revision=revision+1;
         END;",
    )?;
    // Existing deliveries have no wall-clock timestamp.
    db.execute(
        "INSERT INTO preview_posts(delivery)
         SELECT id FROM channel_messages WHERE channel=? AND id NOT IN
            (SELECT delivery FROM preview_posts) ORDER BY id",
        [CHANNEL],
    )?;
    Ok(())
}

impl Inbox {
    pub fn preview(&self, before: i64, limit: i64) -> Result<Page, InboxError> {
        let tx = self.0.conn.unchecked_transaction()?;
        let (enabled, revision) = tx.query_row(
            "SELECT enabled, revision FROM preview_settings",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let mut posts = Vec::new();
        if enabled {
            let mut q = tx.prepare(
                "SELECT post, nickname, CASE WHEN keep_chars IS NULL THEN body
                     ELSE CAST(substr(CAST(body AS TEXT),1,keep_chars) AS BLOB) END, posted
                 FROM preview_posts LEFT JOIN preview_trims USING(post)
                 JOIN deliveries ON delivery=deliveries.id JOIN events USING(event_id)
                 WHERE recipient=X'' AND room_id=? AND hidden=0 AND post<?
                 ORDER BY post DESC LIMIT ?",
            )?;
            let rows = q.query_map((CHANNEL, before, limit), |row| {
                Ok(Post {
                    id: row.get(0)?,
                    nick: row.get(1)?,
                    body: String::from_utf8_lossy(row.get_ref(2)?.as_blob()?).into_owned(),
                    time: row.get(3)?,
                })
            })?;
            posts = rows.collect::<Result<_, _>>()?;
        }
        tx.commit()?;
        Ok(Page {
            enabled,
            revision,
            posts,
        })
    }
}

pub fn moderate(path: &Path, enabled: Option<bool>, hide: Option<i64>) -> Result<(), InboxError> {
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction()?;
    if let Some(id) = hide
        && tx.execute("UPDATE preview_posts SET hidden=1 WHERE post=?", [id])? == 0
    {
        return Err(rusqlite::Error::QueryReturnedNoRows.into());
    }
    tx.execute(
        "UPDATE preview_settings SET enabled=coalesce(?, enabled), revision=revision+1",
        [enabled],
    )?;
    tx.commit()?;
    Ok(())
}
