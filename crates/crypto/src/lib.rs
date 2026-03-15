use std::fmt;
use std::fs;
use std::path::Path;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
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
            signing_key: SigningKey::generate(&mut OsRng),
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
            Ok(Self {
                signing_key: SigningKey::from_bytes(&bytes),
            })
        } else {
            let identity = Self::generate();
            identity.save(path)?;
            Ok(identity)
        }
    }

    /// Save this identity to a JSON file.
    pub fn save(&self, path: &Path) -> Result<(), IdentityError> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(IdentityError::Io)?;
        }
        let stored = StoredKey {
            secret: self.signing_key.to_bytes().to_vec(),
        };
        let data = serde_json::to_string_pretty(&stored).map_err(IdentityError::Serialize)?;
        fs::write(path, data).map_err(IdentityError::Io)?;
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

// ---------------------------------------------------------------------------
// Invite tokens (unchanged)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteToken {
    pub room_id: String,
    pub secret: String,
}

impl InviteToken {
    pub fn parse(raw: &str) -> Result<Self, InviteError> {
        let payload = raw
            .strip_prefix("room://")
            .ok_or(InviteError::MissingScheme)?;
        let (room_id, secret) = payload.split_once('#').ok_or(InviteError::MissingSecret)?;

        if room_id.is_empty() {
            return Err(InviteError::MissingRoomId);
        }

        if secret.is_empty() {
            return Err(InviteError::MissingSecret);
        }

        Ok(Self {
            room_id: room_id.to_owned(),
            secret: secret.to_owned(),
        })
    }
}

impl fmt::Display for InviteToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "room://{}#{}", self.room_id, self.secret)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum InviteError {
    #[error("invite must start with room://")]
    MissingScheme,
    #[error("invite must include a room id")]
    MissingRoomId,
    #[error("invite must include a secret fragment")]
    MissingSecret,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_invite_tokens() {
        let invite = InviteToken::parse("room://abc#shh").unwrap();

        assert_eq!(invite.room_id, "abc");
        assert_eq!(invite.secret, "shh");
        assert_eq!(invite.to_string(), "room://abc#shh");
    }

    #[test]
    fn rejects_invalid_invites() {
        let err = InviteToken::parse("not-an-invite").unwrap_err();
        assert_eq!(err, InviteError::MissingScheme);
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
