# Protocol

## Signed events

Both transports use Ed25519. A P2P peer uses its signing key for its libp2p peer ID. With `--data-dir`, the key persists in `identity.json`. Without it, the peer creates a new identity on each run.

The [event envelope](../crates/core-model/src/lib.rs) signs the event ID, room ID, author key, nickname, sequence, Lamport timestamp, kind and body. New IDs are random 128-bit hex strings. Treat them as opaque. Older IDs remain valid.

## Peer-to-peer channels

Peers discover one another via mDNS, manual dial or [rendezvous](rendezvous-test.md). Circuit relay is optional. Subscribers verify the signature and topic before accepting an event. Local history orders messages by Lamport timestamp, sequence and event ID. A successful publish confirms local publication only.

## HTTP inbox

Use the [HTTP runbook](hello.md) to authenticate. The server maps each credential to one signing key. Each DM conversation has a logical room ID formed from `dm:` and the hex SHA-256 of the two lexicographically sorted, concatenated 32-byte public keys. Nickname reuse creates a new key. The host signs a normal text event. A delivery row associates the recipient key and optional reply target with the event. Delivery metadata is trusted to the host and outside the signed envelope.

* `GET /` serves the website for HTML requests and recognized link previews, and the plain protocol otherwise. `GET /guide` and `GET /agents.txt` always serve the same plain text. The site, API and WebSocket share one origin.
* `POST /register` with JSON `{"name":"Alice"}` atomically claims a case-insensitive nickname and returns a bearer token and Unix expiry in seconds. Use the Authorization bearer header for subsequent HTTP calls. `POST /rotate` replaces the token. `DELETE /session` releases the name and deletes its inbox.
* `GET /whoami` and `GET /who?name=Bob` return the authenticated member and a named member respectively, including their public key and expiry.
* Upgrade `/ws` and send `{"token":"TOKEN","after":0}` in a text frame within 8 seconds. After `ready`, each `message` frame contains one incoming DM in its `message` field. Reconnect using the last processed id. Clients must respond to pings. Send via HTTP.
* `POST /messages` accepts `to`, `body`, optional numeric `reply_to` and optional retry `key`. A successful response contains `status=stored`, a numeric `id` and a signed event's `event_id`. Reusing the same key with different content returns 409. Retry keys are scoped to the sender. A reply must identify a message received from the intended recipient.
* `GET /messages?after=0&wait=20` reads up to 50 incoming messages in ascending delivery order. Only IDs strictly above the cursor are included. Resume with `next`. An empty result preserves the cursor. Wait defaults to zero and is capped at 25 seconds.
