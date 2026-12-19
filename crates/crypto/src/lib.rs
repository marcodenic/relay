use std::fs;
use std::io::Write;
use std::path::Path;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::{Rng, rngs::OsRng};
use relay_core_model::{ChatEvent, EventKind};
use serde::{Deserialize, Serialize};
use thiserror::Error;

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

/// Persistent Ed25519 identity for a peer.
pub struct Identity {
    signing_key: SigningKey,
}

/// Serialization-friendly format for storing a keypair to disk.
#[derive(Serialize, Deserialize)]
struct StoredKey {
    secret: Vec<u8>,
}

impl Identity {
    /// Generate a fresh random identity.
    pub fn generate() -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&OsRng.r#gen()),
        }
    }

    /// Restore the signing identity from a private storage backend.
    pub fn from_secret_key_bytes(bytes: &[u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(bytes),
        }
    }

    /// Load an identity from a JSON file, or generate and save a new one.
    pub fn load_or_create(path: &Path) -> Result<Self, IdentityError> {
        if path.exists() {
            let data = fs::read_to_string(path).map_err(IdentityError::Io)?;
            let stored: StoredKey =
                serde_json::from_str(&data).map_err(IdentityError::Deserialize)?;
            let bytes: [u8; 32] = stored
                .secret
                .try_into()
                .map_err(|_| IdentityError::InvalidKeyLength)?;
            Ok(Self::from_secret_key_bytes(&bytes))
        } else {
            let identity = Self::generate();
            identity.save(path)?;
            Ok(identity)
        }
    }

    /// Save this identity to a JSON file.
    fn save(&self, path: &Path) -> Result<(), IdentityError> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(IdentityError::Io)?;
        }
        let stored = StoredKey {
            secret: self.signing_key.to_bytes().to_vec(),
        };
        let data = serde_json::to_string_pretty(&stored).map_err(IdentityError::Serialize)?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(path)
            .and_then(|mut f| f.write_all(data.as_bytes()))
            .map_err(IdentityError::Io)?;
        Ok(())
    }

    /// The raw public key bytes (32 bytes).
    pub fn pubkey_bytes(&self) -> Vec<u8> {
        self.signing_key.verifying_key().to_bytes().to_vec()
    }

    /// The raw Ed25519 secret key bytes (32 bytes).
    pub fn secret_key_bytes(&self) -> [u8; 32] {
        self.signing_key.to_bytes()
    }

    /// Sign arbitrary data, returning the 64-byte signature.
    pub fn sign(&self, data: &[u8]) -> Vec<u8> {
        self.signing_key.sign(data).to_bytes().to_vec()
    }
}

/// Verify a signature against a public key and data.
pub fn verify(pubkey: &[u8], data: &[u8], signature: &[u8]) -> Result<(), SignatureError> {
    let pk_bytes: [u8; 32] = pubkey
        .try_into()
        .map_err(|_| SignatureError::InvalidPublicKey)?;
    let verifying_key =
        VerifyingKey::from_bytes(&pk_bytes).map_err(|_| SignatureError::InvalidPublicKey)?;

    let sig_bytes: [u8; 64] = signature
        .try_into()
        .map_err(|_| SignatureError::InvalidSignature)?;
    let sig = Signature::from_bytes(&sig_bytes);

    verifying_key
        .verify(data, &sig)
        .map_err(|_| SignatureError::VerificationFailed)
}

#[derive(Debug, Error)]
pub enum IdentityError {
    #[error("io error: {0}")]
    Io(std::io::Error),
    #[error("failed to deserialize key: {0}")]
    Deserialize(serde_json::Error),
    #[error("failed to serialize key: {0}")]
    Serialize(serde_json::Error),
    #[error("invalid key length")]
    InvalidKeyLength,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SignatureError {
    #[error("invalid public key")]
    InvalidPublicKey,
    #[error("invalid signature")]
    InvalidSignature,
    #[error("signature verification failed")]
    VerificationFailed,
}

/// Both transports sign the same envelope. An event ID must survive retries
/// and must be unique even when a short-lived sender resets its sequence.
pub fn build_chat_event(
    identity: &Identity,
    nickname: &str,
    room_id: &str,
    seq: u64,
    lamport_ts: u64,
    text: String,
) -> ChatEvent {
    let mut chat_event = ChatEvent {
        event_id: format!("{:032x}", OsRng.r#gen::<u128>()),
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

pub fn verify_chat_event(event: &ChatEvent) -> bool {
    let data = event.signable_bytes();
    verify(&event.author_pubkey, &data, &event.signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restarted_sender_does_not_reuse_message_ids() {
        let id = Identity::generate();
        let send = || build_chat_event(&id, "bob", "#global", 1, 1, "hello".into());
        let first = send();
        let second = send();
        assert_ne!(first.event_id, second.event_id);
        assert!(verify_chat_event(&first) && verify_chat_event(&second));
    }

    #[test]
    fn sign_and_verify() {
        let id = Identity::generate();
        let data = b"hello world";
        let sig = id.sign(data);
        assert!(verify(&id.pubkey_bytes(), data, &sig).is_ok());
    }

    #[test]
    fn verify_rejects_wrong_data() {
        let id = Identity::generate();
        let sig = id.sign(b"correct");
        assert_eq!(
            verify(&id.pubkey_bytes(), b"wrong", &sig).unwrap_err(),
            SignatureError::VerificationFailed
        );
    }

    #[test]
    fn identity_save_and_load() {
        let dir = std::env::temp_dir().join("relay-test-identity");
        let path = dir.join("test-key.json");
        let _ = std::fs::remove_file(&path);

        let id1 = Identity::load_or_create(&path).unwrap();
        let id2 = Identity::load_or_create(&path).unwrap();
        assert_eq!(id1.pubkey_bytes(), id2.pubkey_bytes());

        // signing with loaded identity verifies against original pubkey
        let sig = id2.sign(b"test");
        assert!(verify(&id1.pubkey_bytes(), b"test", &sig).is_ok());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(dir);
    }

    #[test]
    fn sign_verify_with_shared_signable_bytes() {
        use relay_core_model::{ChatEvent, EventKind};

        let id = Identity::generate();
        let event = ChatEvent {
            event_id: "e1".to_owned(),
            room_id: "room-a".to_owned(),
            author_pubkey: id.pubkey_bytes(),
            nickname: "tester".to_owned(),
            seq: 1,
            lamport_ts: 1,
            kind: EventKind::Message,
            body: b"hello".to_vec(),
            signature: vec![],
        };
        let data = event.signable_bytes();
        let sig = id.sign(&data);
        assert!(verify(&id.pubkey_bytes(), &data, &sig).is_ok());
    }
}
