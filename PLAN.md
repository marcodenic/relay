Build this as a desktop-first **Rust + libp2p** project with a terminal client first.
Tauri is still part of the plan, but as a later desktop UI phase after the terminal prototype proves the networking model.

# Goal

An open-source IRC-like peer-to-peer chat app with:

* persistent identity
* one default global room
* user-created public rooms
* user-created private rooms
* local-first history
* no central chat server

Desktop first:

* Linux
* macOS
* Windows

# Core decisions

## Networking model

Every app instance is a peer node.

Use:

* `libp2p` for networking
* `gossipsub` for live room messaging
* `Kademlia` + `mDNS` + `rendezvous` for discovery
* QUIC first, TCP fallback
* Noise + Yamux

Rooms map to topics:

* `chat/global/v1`
* `chat/public/<room_slug>/v1`
* `chat/private/<room_id>/<key_id>/v1`

## Rendezvous vs relay

Treat these as separate roles:

* **rendezvous server**: helps peers find each other
* **relay node**: forwards traffic only when direct connectivity fails

Requirements:

* run one default rendezvous server on your VPS
* relay support exists, but can be disabled independently
* the client must support `rendezvous on / relay off`
* that mode must be part of testing so direct P2P can be proven

## Identity model

Use public-key identity, not usernames as authority.

Each device has:

* Ed25519 keypair
* `PeerId`
* nickname

For v1, each device can be its own identity.
Device linking can come later.

## Event model

All chat state is append-only signed events.

```rust
struct ChatEvent {
    event_id: String,
    room_id: String,
    author_pubkey: Vec<u8>,
    seq: u64,
    lamport_ts: u64,
    kind: EventKind,
    body: Vec<u8>,
    signature: Vec<u8>,
}
```

`EventKind` should at least include:

* `Message`
* `Join`
* `Leave`
* `NickUpdate`
* `RoomCreate`
* `RoomMetaUpdate`
* `GrantOp`
* `RevokeOp`
* `Ban`
* `Unban`
* `HistoryRequest`
* `HistoryOffer`

Ordering target:

* Lamport clock
* author sequence number
* event id tie-break

Do not chase perfect global ordering.

## Room and moderation model

Room ownership and moderation are derived from signed control events.

Clients enforce room state locally by reducing control events into:

* owner
* op set
* banned set
* room metadata
* key version
* access mode

Important:

* there is no central enforcement layer
* bans mean compliant clients ignore future events from banned users
* private-room bans do not remove old read access unless the room key is rotated

## Private rooms

For private rooms:

* generate random `room_id`
* derive room key from password or invite secret with Argon2id
* encrypt payloads with XChaCha20-Poly1305
* keep topic naming separate from the password itself

Invite format:

* `room://<room_id>#<secret>`

## History model

Live delivery uses pubsub.
Catch-up uses peer-to-peer history sync.

When joining a room:

* ask peers for room summary
* request events after local cursor
* verify signatures
* merge into SQLite

# UX

Keep the UI simple and IRC-like.

Main layout:

* left: rooms
* center: messages
* right: members / room actions
* top: identity + connectivity

Required screens and flows:

* first launch: choose nickname, generate identity
* create room
* join room by invite
* connectivity diagnostics

## Info channel

The app must include a built-in info channel for network events.

Show:

* peer discovered
* dial started
* dial failed with reason
* identify completed
* room subscription success/failure
* relay reservation established
* hole-punch result
* connection mode change: direct / punched / relayed / offline

This is required, not optional.

# Storage

Use SQLite for:

* identities
* rooms
* memberships
* events
* room state snapshots
* known peers
* blocks

# Repo layout

```text
apps/
  debug-cli/
  desktop-tauri/ later
crates/
  core-model/
  crypto/
  network/
  storage/
  room-state/
  sync/
  app-services/
docs/
  architecture.md
  protocol.md
  threat-model.md
  roadmap.md
.github/
  workflows/
```

Crate intent:

* `core-model`: shared event and protocol types
* `crypto`: key handling, signing, room encryption
* `network`: libp2p swarm, discovery, transport, diagnostics
* `storage`: SQLite schema and queries
* `room-state`: deterministic reduction and permissions
* `sync`: history exchange and cursors
* `app-services`: client-facing orchestration shared by terminal and later GUI clients

# Client API

Keep the client-facing API small.

Commands:

* `create_identity(nickname)`
* `list_rooms()`
* `create_room(name, password_opt, visibility)`
* `join_room(invite_or_room_info)`
* `leave_room(room_id)`
* `send_message(room_id, text)`
* `grant_op(room_id, target_pubkey)`
* `revoke_op(room_id, target_pubkey)`
* `ban_user(room_id, target_pubkey)`
* `unban_user(room_id, target_pubkey)`
* `set_nick(nickname)`
* `get_network_status()`
* `set_relay_enabled(enabled)`
* `set_rendezvous_nodes(nodes)`
* `get_network_log()`
* `export_invite(room_id)`
* `import_invite(link)`

Events:

* `network/status`
* `network/log`
* `room/message`
* `room/state_changed`
* `room/member_list_changed`
* `sync/progress`
* `toast/error`

# Protocol docs to write first

Write these before substantial implementation:

* `docs/architecture.md`
* `docs/protocol.md`

`protocol.md` must define:

* event envelope
* signature coverage
* canonical serialization
* room state reduction rules
* moderation precedence
* history sync messages
* what is encrypted vs public
* key rotation rules
* protocol versioning in topics and invites

# Roadmap

## Phase 0

* Rust workspace
* terminal debug client
* SQLite migrations
* `architecture.md`
* `protocol.md`
* tracing/logging

## Phase 1

Local-only app:

* IRC-like UI
* identities
* local rooms
* local event pipeline
* SQLite persistence

## Phase 2

LAN P2P:

* libp2p node
* mDNS
* global room
* LAN message delivery
* basic diagnostics

## Phase 3

Internet P2P without relay:

* Kademlia
* rendezvous server on VPS
* identify protocol
* direct QUIC/TCP connections
* invite by peer address
* explicit `relay off` test mode

## Phase 4

NAT survivability:

* AutoNAT
* hole punching
* relay support
* independent relay toggle
* better diagnostics

## Phase 5

Private rooms and moderation:

* encrypted private rooms
* owner/op flow
* bans and blocks
* room-state reduction

## Phase 6

History sync:

* room cursors
* missing-event fetch
* offline catch-up
* anti-entropy exchange

## Phase 7

Polish:

* notifications
* packaging and CI
* community network config import/export
* device linking later if still wanted

## Phase 8

Tauri desktop app:

* build `apps/desktop-tauri`
* reuse the same shared crates and app-services layer
* bring the network info channel into a desktop diagnostics view
* keep the terminal client as a test harness even after the GUI exists

# Open-source model

Open-source both:

* client app
* rendezvous/relay helper binary

Long term, users should be able to choose a network, similar to IRC networks.
A network can define:

* rendezvous nodes
* relay nodes
* default lobby topic
* compatibility version

# Risks

* NAT traversal will still fail sometimes
* relay can hide direct-connect problems if left on all the time
* the global room will attract spam
* history sync is harder than live messaging
* multi-device identity UX will be expected before it is ready

# Build brief

If delegating implementation, the brief is:

* terminal-first
* Tauri later, not removed
* Rust workspace
* SQLite local storage
* libp2p networking
* signed append-only event model
* rendezvous-backed discovery
* relay optional, independently disableable
* built-in connection log/info channel
* optimize for a working two-device prototype first
