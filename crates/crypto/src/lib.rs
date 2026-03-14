use std::fmt;

use thiserror::Error;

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
    use super::{InviteError, InviteToken};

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
}
