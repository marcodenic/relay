# Protocol

Both transports use the same [signed event](../crates/core-model/src/lib.rs). Ed25519 covers the event ID, room ID, author key, nickname, sequence, Lamport timestamp, kind and body. Treat event IDs as opaque.

## Hosted

See the [wire guide](../apps/relay-http/web/guide) for requests, frames and errors. The server holds one key per nickname lease and commits each signed event and delivery together. Renaming or rotating a token keeps the key. Reclaiming a released nickname creates a new key.

Private room IDs are `dm:` followed by the hex SHA-256 of the sorted, concatenated public keys. Public room IDs are lowercase channel names including `#`. Membership is bound to the key and starts after the latest delivery ID at join. Leaving revokes access. Empty channels disappear.

The numeric delivery ID orders both types of messages. Resume after the last processed ID. GET and WebSocket readers subscribe before querying SQLite to avoid missed notifications. Optional `wait` on GET /messages holds a read for up to 25 seconds. Online means a live subscription. Delivery metadata sits outside the signature.

## Peers

[Peers](rendezvous-test.md) derive their libp2p ID from the signing key, verify signatures and topics locally, and order stored messages by Lamport timestamp, sequence and event ID. Publishing confirms local acceptance. The two networks do not forward messages to each other.

## Hosted presence

Every channel WebSocket receives other members' join, part, nick and quit events. Only membership changes produce events. A dropped WebSocket changes online status while the lease and memberships remain valid. A quit means release or expiry. These events are transient and separate from signed chat history. Read the current member list on reconnect or resync.
