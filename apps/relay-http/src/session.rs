use anyhow::ensure;
use axum::http::StatusCode;
use fs2::FileExt;
use rand::{Rng, distributions::Alphanumeric, rngs::OsRng};
use relay_crypto::Identity;
use relay_storage::inbox::{Account, Inbox};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Semaphore, broadcast, watch};

pub type Shared = Arc<Session>;
pub type Failure = (StatusCode, &'static str);
pub type Token = [u8; 32];
pub const INTERNAL: Failure = (StatusCode::INTERNAL_SERVER_ERROR, "inbox unavailable");
pub const INVALID: Failure = (StatusCode::UNAUTHORIZED, "invalid or expired credential");
pub const LIMIT: Failure = (
    StatusCode::TOO_MANY_REQUESTS,
    "rate limit reached, try again in a minute",
);

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
pub fn digest(token: &str) -> Token {
    Sha256::digest(token.as_bytes()).into()
}
fn secret() -> String {
    OsRng
        .sample_iter(Alphanumeric)
        .take(48)
        .map(char::from)
        .collect()
}

pub struct Session {
    state: Mutex<Directory>,
    pub sockets: Arc<Semaphore>,
    pub stats: tokio::sync::Mutex<Option<(Instant, axum::body::Bytes)>>,
    _lock: File,
}

#[derive(serde::Deserialize)]
struct Resident {
    name: String,
    digest: Token,
}

pub struct Directory {
    resident: Option<Resident>,
    pub inbox: Inbox,
    pub members: HashMap<Token, Member>,
    registrations: Window,
    pub sends: Window,
    pub history: Window,
}
pub struct Member {
    pub name: String,
    pub identity: Identity,
    pub expires: i64,
    pub changed: watch::Sender<()>,
    pub presence: broadcast::Sender<Arc<str>>,
    requests: Window,
}
impl Member {
    pub fn online(&self) -> bool {
        self.expires > now() && self.changed.receiver_count() > 0
    }

    fn restore(a: Account) -> Self {
        Self {
            name: a.name,
            identity: Identity::from_secret_key_bytes(&a.seed),
            expires: a.expires,
            changed: watch::channel(()).0,
            presence: broadcast::channel(128).0,
            requests: Window::new(),
        }
    }
}
pub struct Window {
    start: Instant,
    count: u32,
}
impl Window {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            count: 0,
        }
    }
    pub fn check(&mut self, max: u32) -> Result<(), Failure> {
        if self.start.elapsed() >= Duration::from_secs(60) {
            *self = Self::new();
        }
        if self.count >= max {
            return Err(LIMIT);
        }
        self.count += 1;
        Ok(())
    }
}

pub fn validate(name: &str) -> Result<(), Failure> {
    if (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        Ok(())
    } else {
        Err((
            StatusCode::BAD_REQUEST,
            "use 1–32 letters A–Z, digits, underscores or hyphens",
        ))
    }
}

impl Directory {
    fn check_available(&self, name: &str) -> Result<(), Failure> {
        if self.lookup(name).is_ok()
            || self
                .resident
                .as_ref()
                .is_some_and(|r| r.name.eq_ignore_ascii_case(name))
        {
            return Err((StatusCode::CONFLICT, "nickname already taken"));
        }
        Ok(())
    }

    fn check_mutable(&self, key: Token) -> Result<(), Failure> {
        if self.resident.as_ref().is_some_and(|r| r.digest == key) {
            return Err((StatusCode::FORBIDDEN, "managed locally"));
        }
        Ok(())
    }

    pub fn rename(&mut self, key: Token, name: String) -> Result<(), Failure> {
        validate(&name)?;
        self.expire()?;
        self.check_mutable(key)?;
        let member = self.member(&key)?;
        if !member.name.eq_ignore_ascii_case(&name) {
            self.check_available(&name)?;
        }
        let old = member.name.clone();
        let id = member.identity.pubkey_bytes();
        let rooms = self.inbox.joined(&id).map_err(|_| INTERNAL)?;
        self.inbox.rename(&key, &name).map_err(|_| INTERNAL)?;
        for room in rooms {
            self.announce(&room, &id, "nick", &old, Some(&name));
        }
        self.members.get_mut(&key).ok_or(INVALID)?.name = name;
        Ok(())
    }

    pub fn member(&self, key: &Token) -> Result<&Member, Failure> {
        self.members
            .get(key)
            .filter(|m| m.expires > now())
            .ok_or(INVALID)
    }

    pub fn lookup(&self, name: &str) -> Result<&Member, Failure> {
        self.members
            .values()
            .find(|m| m.name.eq_ignore_ascii_case(name) && m.expires > now())
            .ok_or((StatusCode::NOT_FOUND, "nickname not registered"))
    }

    pub fn authenticate(&mut self, key: Token) -> Result<Token, Failure> {
        // A local reservation can claim a fresh ordinary lease after expiry.
        if self.member(&key).is_err()
            && let Some(r) = &self.resident
            && r.digest == key
        {
            let name = r.name.clone();
            self.expire()?;
            self.create(name, key)?;
        }
        let m = self
            .members
            .get_mut(&key)
            .filter(|m| m.expires > now())
            .ok_or(INVALID)?;
        m.requests.check(60)?;
        Ok(key)
    }

    pub fn register(&mut self, name: String) -> Result<(String, i64), Failure> {
        validate(&name)?;
        self.registrations.check(30)?;
        self.expire().map_err(|_| INTERNAL)?;
        self.check_available(&name)?;
        let token = secret();
        let expires = self.create(name, digest(&token))?;
        Ok((token, expires))
    }

    fn create(&mut self, name: String, key: Token) -> Result<i64, Failure> {
        if self.members.len() >= 256 {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "test network full"));
        }
        let expires = now() + 86400;
        let account = Account {
            name,
            expires,
            digest: key,
            seed: Identity::generate().secret_key_bytes(),
        };
        self.inbox.register(&account).map_err(|_| INTERNAL)?;
        self.members
            .insert(account.digest, Member::restore(account));
        Ok(expires)
    }

    pub fn rotate(&mut self, key: Token) -> Result<String, Failure> {
        self.member(&key)?;
        self.check_mutable(key)?;
        let token = secret();
        let new = digest(&token);
        self.inbox.rotate(&key, &new).map_err(|_| INTERNAL)?;
        let mut member = self.members.remove(&key).ok_or(INVALID)?;
        // Closing the old channel terminates existing streams and waiting reads.
        member.changed = watch::channel(()).0;
        self.members.insert(new, member);
        Ok(token)
    }

    pub fn release(&mut self, key: Token) -> Result<(), Failure> {
        let member = self.members.get(&key).ok_or(INVALID)?;
        let id = member.identity.pubkey_bytes();
        let rooms = self.inbox.joined(&id).map_err(|_| INTERNAL)?;
        self.inbox.release(&key, &id).map_err(|_| INTERNAL)?;
        for room in rooms {
            self.announce(&room, &id, "quit", &member.name, None);
        }
        self.members.remove(&key);
        Ok(())
    }

    pub fn expire(&mut self) -> Result<(), Failure> {
        let expired: Vec<_> = self
            .members
            .iter()
            .filter(|(_, m)| m.expires <= now())
            .map(|(k, _)| *k)
            .collect();
        for key in expired {
            self.release(key)?;
        }
        Ok(())
    }
}

impl Session {
    pub fn open(path: &Path) -> anyhow::Result<Shared> {
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                fs::metadata(path)?.permissions().mode() & 0o077 == 0,
                "use a private data directory (mode 0700)"
            );
        }
        let lock = File::create(path.join("session.lock"))?;
        lock.try_lock_exclusive()?;
        let inbox = Inbox::open(&path.join("direct.db"))?;
        let members = inbox
            .accounts()?
            .into_iter()
            .map(|a| (a.digest, Member::restore(a)))
            .collect();
        let resident = match fs::read(path.join("resident.json")) {
            Ok(data) => {
                let r: Resident = serde_json::from_slice(&data)?;
                ensure!(validate(&r.name).is_ok(), "invalid resident name");
                Some(r)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let mut state = Directory {
            resident,
            members,
            inbox,
            registrations: Window::new(),
            sends: Window::new(),
            history: Window::new(),
        };
        ensure!(state.expire().is_ok(), "could not expire old accounts");
        if let Some(r) = &state.resident {
            ensure!(
                state
                    .members
                    .iter()
                    .all(|(key, m)| (key == &r.digest) == m.name.eq_ignore_ascii_case(&r.name)),
                "resident name or credential already in use"
            );
        }
        Ok(Arc::new(Self {
            state: Mutex::new(state),
            sockets: Arc::new(Semaphore::new(128)),
            stats: Default::default(),
            _lock: lock,
        }))
    }

    // Run all SQLite access off the executor. Membership and delivery changes
    // share one lock so a release cannot race with delivery to a recycled name.
    pub async fn run<T: Send + 'static>(
        self: &Arc<Self>,
        job: impl FnOnce(&mut Directory) -> Result<T, Failure> + Send + 'static,
    ) -> Result<T, Failure> {
        let session = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = session.state.lock().map_err(|_| INTERNAL)?;
            job(&mut db)
        })
        .await
        .map_err(|_| INTERNAL)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_invalidates_access_and_releases_the_name() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("test");
        let session = Session::open(&dir).unwrap();
        let mut db = session.state.lock().unwrap();
        let (token, _) = db.register("Alice".into()).unwrap();
        let key = digest(&token);
        let original = db.member(&key).unwrap().identity.pubkey_bytes();
        db.members.get_mut(&key).unwrap().expires = now() - 1;
        assert_eq!(db.authenticate(key).unwrap_err(), INVALID);
        let (fresh, _) = db.register("alice".into()).unwrap();
        assert_ne!(
            db.member(&digest(&fresh)).unwrap().identity.pubkey_bytes(),
            original
        );
        assert_eq!(db.inbox.accounts().unwrap().len(), 1);
    }

    #[test]
    fn reserved_nickname_survives_expiry_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        drop(Session::open(&path).unwrap());
        let key = digest("local token");
        fs::write(
            path.join("resident.json"),
            serde_json::json!({"name":"Operator","digest":key}).to_string(),
        )
        .unwrap();
        {
            let session = Session::open(&path).unwrap();
            let mut db = session.state.lock().unwrap();
            assert_eq!(
                db.register("operATOR".into()).unwrap_err().0,
                StatusCode::CONFLICT
            );
            let (other, _) = db.register("other".into()).unwrap();
            assert!(db.rename(digest(&other), "operator".into()).is_err());
            assert_eq!(db.authenticate(key).unwrap(), key);
            assert!(db.rotate(key).is_err());
            assert!(db.rename(key, "other2".into()).is_err());
            db.members.get_mut(&key).unwrap().expires = now() - 1;
            assert_eq!(db.authenticate(key).unwrap(), key);
            assert_eq!(db.member(&key).unwrap().name, "Operator");
        }
        let session = Session::open(&path).unwrap();
        assert_eq!(
            session.state.lock().unwrap().authenticate(key).unwrap(),
            key
        );
    }
}
