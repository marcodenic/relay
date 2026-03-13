Yes. Build it as a **Tauri 2 + Rust + libp2p** desktop app, not as an IPFS app.

Why this stack:

* **Tauri 2** gives you a Rust core plus web UI and is a good fit for a desktop-first app on Linux, macOS, and Windows. ([Tauri][1])
* **libp2p** already has the pieces you need for a serverless internet chat app: encrypted connections, peer discovery, pubsub, relay support, AutoNAT, and hole punching for NAT traversal. ([libp2p][2])
* Tauri cross-compilation is still not “build every platform from one machine”; you usually build each target in CI on native runners. ([Tauri][3])

The important architectural choice is this:

**No central chat server** does **not** have to mean **no rendezvous/relay assistance at all**.
For a usable first version, you want:

* no central message server
* one default rendezvous server on your VPS for discovery
* relay support designed in from day one, but independently disableable from rendezvous
* optional community-run rendezvous/relay nodes later
* app still works directly peer-to-peer whenever possible

That gets you very close to your “free like IRC” goal without making first-run connectivity miserable.

---

## Product definition

Build an open-source desktop app that feels like old IRC:

* nickname + persistent identity
* one default global channel
* user-created public rooms
* user-created private rooms with passwords
* room owner, ops, bans, invite-style controls later
* direct messages later
* no central chat server
* local-first history
* install on all your devices and join the same network identity or linked identities

The core mental model:

* every app instance is a **peer node**
* rooms are **gossipsub topics**
* room ownership and moderation are **signed control messages**
* history is **pulled from peers** and cached locally
* discovery is **DHT + mDNS on LAN + rendezvous + optional known peers**
* NAT traversal uses **libp2p hole punching + relay fallback** ([libp2p][2])

---

# Recommended architecture

## 1. App layers

### UI layer

Tauri frontend:

* SolidJS or Svelte
* IRC-like layout:

  * left sidebar: rooms
  * main pane: messages
  * right pane: members / ops
  * status bar: peer count, connectivity, relay/direct status
  * info channel: structured connection and peer logs for debugging

### Native core

Rust/Tauri commands:

* identity management
* networking
* message store
* room membership
* moderation state
* sync / replay
* encryption helpers

### Networking

Rust `libp2p` node:

* transport: QUIC first, TCP fallback
* security: Noise
* muxing: Yamux
* pubsub: Gossipsub
* discovery: Kademlia DHT + mDNS on LAN
* NAT: AutoNAT + hole punching + circuit relay fallback ([libp2p][2])

### Storage

SQLite via `sqlx` or `rusqlite`

* identities
* room metadata
* message log
* moderation log
* peer cache
* sync cursors

---

## 2. Network model

Each running app is a node with:

* `PeerId`
* long-lived Ed25519 identity key
* local database
* subscriptions to rooms
* small cache of known peers

### Network roles

Treat discovery and relay as separate roles:

* **rendezvous server**: helps peers find each other
* **relay node**: only forwards traffic when direct connectivity fails

Important:

* the relay node must be able to be disabled independently of the rendezvous server
* the client must be testable in **rendezvous-on / relay-off** mode
* that mode is required to prove the app still works as true peer-to-peer when the network allows it

### Rooms

Each room maps to a deterministic topic string:

* `chat/global/v1`
* `chat/public/<room_slug>/v1`
* `chat/private/<room_id>/<key_id>/v1`

Do **not** make the topic just `hash(password)`.
Better:

* room has a random `room_id`
* password derives a symmetric join key
* topic is based on `room_id`
* content is encrypted with the room key

That way:

* room naming is nicer
* password changes are possible
* you can rotate keys later
* metadata and content are separate

### Global room

Ship one hardcoded topic:

* `chat/global/v1`

Every node auto-joins on first launch.

---

## 3. Identity model

Use public-key identity, not usernames as authority.

Each device has:

* Ed25519 keypair
* `peer_id`
* nickname
* optional profile metadata

### Multi-device

Support two modes:

#### Simple mode

Each device is its own identity.
Fastest to build.

#### Linked-device mode

Primary identity signs secondary device keys:

* phone
* laptop
* desktop

This is better long term, but v1 can skip it.

Recommended:

* v1: separate identities per device
* v1.5: QR-code device linking

---

## 4. Message model

All messages are append-only signed events.

```rust
struct ChatEvent {
    event_id: String,           // hash of canonical bytes
    room_id: String,
    author_pubkey: Vec<u8>,
    seq: u64,
    lamport_ts: u64,
    kind: EventKind,
    body: Vec<u8>,              // plaintext for public rooms, encrypted for private rooms
    signature: Vec<u8>,
}
```

`EventKind`:

* `Message`
* `Join`
* `Leave`
* `NickUpdate`
* `RoomMetaUpdate`
* `GrantOp`
* `RevokeOp`
* `Ban`
* `Unban`
* `DeleteTombstone` maybe later
* `HistoryOffer`
* `HistoryRequest`

### Ordering

Do not chase perfect global ordering.
Use:

* lamport clock
* author sequence number
* tie-break by event id

That is good enough for IRC-like chat.

---

## 5. Moderation and room ownership

The creator of a room becomes owner by publishing a signed `RoomCreate` event.

Room authority is derived from signed control events:

* owner can promote ops
* ops can mute/ban if policy allows
* clients enforce the latest valid room state locally

Important:
there is no central server to “enforce” bans. Enforcement is social/cryptographic:

* clients ignore banned users’ future room events
* peers may stop forwarding known-invalid room events later as an optimization

### Room state model

Maintain room state as a deterministic reduction over control events:

* owner key
* op set
* banned set
* room title / topic
* password key version
* access mode

This makes the system auditable and easy to sync.

---

## 6. Private rooms and passwords

For private rooms:

* generate random `room_id`
* user sets password
* derive room key using Argon2id
* encrypt message bodies with XChaCha20-Poly1305
* publish encrypted payloads over the room topic

Store:

* encrypted room metadata locally
* join token like `room://<room_id>#<secret>`

### Invite flow

* copy invite link
* scan QR between devices
* paste link into app

This is much better than “type a password and hope topic hashes match”.

---

## 7. Discovery strategy

Use four layers.

### Layer 1: LAN discovery

mDNS for same-network devices.

Great for:

* your own devices at home
* office / coffee shop
* zero-config testing

### Layer 2: DHT

Kademlia for internet peer discovery.

Peers:

* announce themselves
* discover peers for topics
* maintain a rolling peer set

### Layer 3: rendezvous server

Use one default rendezvous server on your VPS.

It should:

* register live peers for a network
* help first-run discovery succeed
* be open-source so communities can run their own network entrypoint

Important:

* rendezvous is discovery infrastructure, not a chat server
* rendezvous must remain useful even when relay is disabled

### Layer 4: known peers / invite peers

User can add:

* invite link
* peer address QR
* saved friend/contact peer

This helps bootstrap real usage.

### Optional later: community-run networks

Not chat servers.
Just well-known rendezvous/relay nodes.

You can open-source a tiny helper binary so the community can run them.

---

## 8. NAT strategy

This is not a non-issue, but it is not a dealbreaker either.

Design for:

1. direct QUIC/TCP if reachable
2. hole punching if behind NAT
3. relay if both direct methods fail and relay is enabled

That is the real-world pattern libp2p is built for. ([libp2p][2])

Required product behavior:

* relay is a separate network feature flag from rendezvous
* client settings should allow `rendezvous on + relay off`
* this mode should be part of manual test coverage and diagnostics UI

Important product decision:

* v1 should expose connection quality and network events in UI:

  * direct
  * punched
  * relayed
  * offline
  * dial attempt / fail reason
  * peer discovered / identified
  * relay reservation active or unavailable

Do not hide it. It will save endless debugging pain.

---

## 9. History model

Pure pubsub alone is not enough because offline users miss messages.

Use a lightweight anti-entropy/history sync design:

### Live path

New messages flow over gossipsub.

### Catch-up path

When joining a room:

* ask connected peers for room head summary
* request events after your last known cursor
* fetch missing chunks
* verify signatures
* merge into local DB

### Retention

* default keep last N days or N messages per room
* user can pin rooms for full retention

This is much more practical than trying to use IPFS-style immutable content for realtime chat.

---

## 10. Spam / abuse controls

Without a server, you need client-side filters.

Ship these in v1:

* room ban list
* per-user block
* rate limits per author
* message size cap
* per-room slow mode toggle for ops
* optional proof-of-work or join-age gating later

For the global room:

* probably require local block/mute from day one
* global room will attract noise

---

# Rust crate recommendations

Use these unless Claude finds a compelling compatibility issue.

## Core

* `tauri`
* `tokio`
* `serde`
* `serde_json`
* `tracing`
* `thiserror`
* `anyhow`

## Networking

* `libp2p`

  * gossipsub
  * kad
  * mdns
  * rendezvous
  * identify
  * relay
  * autonat
  * dcutr / hole punching support as available in current rust-libp2p

## Crypto

* `ed25519-dalek` if needed outside libp2p identity handling
* `argon2`
* `chacha20poly1305`
* `rand`
* `sha2`

## Storage

* `sqlx` + SQLite
  or
* `rusqlite` for a smaller/simple start

## Tauri plugins

Likely useful:

* dialog
* fs
* store
* notification
* deep-link
* clipboard-manager
* updater later

Check plugin support per target while implementing because Tauri plugin support varies by platform. ([Tauri][4])

---

# Suggested repository structure

```text
p2p-irc/
  apps/
    desktop-tauri/
      src/
      src-tauri/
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

### Crate roles

#### `core-model`

Shared structs:

* events
* room metadata
* API payloads
* protocol versions

#### `crypto`

* key generation
* signing / verify
* room key derivation
* payload encryption

#### `network`

* libp2p swarm
* topic subscription
* peer discovery
* transport lifecycle
* relay/direct diagnostics

#### `storage`

* SQLite schema
* queries
* message persistence
* state snapshots

#### `room-state`

* reduce control events into room state
* op list
* bans
* permissions checks

#### `sync`

* cursors
* room summary exchange
* history request/response

#### `app-services`

* Tauri-facing orchestration layer
* commands/events to frontend

---

# SQLite schema sketch

## tables

### `identities`

* `id`
* `pubkey`
* `private_key_encrypted`
* `nickname`
* `created_at`

### `rooms`

* `room_id`
* `slug`
* `display_name`
* `topic`
* `visibility`
* `key_version`
* `created_by`
* `created_at`

### `room_membership`

* `room_id`
* `joined_at`
* `last_cursor`
* `is_favorite`

### `events`

* `event_id`
* `room_id`
* `author_pubkey`
* `seq`
* `lamport_ts`
* `kind`
* `body_blob`
* `is_encrypted`
* `created_at`

### `room_state_snapshots`

* `room_id`
* `snapshot_json`
* `applied_event_id`
* `updated_at`

### `known_peers`

* `peer_id`
* `addresses_json`
* `last_seen`
* `trust_level`

### `blocks`

* `subject_pubkey`
* `scope`

---

# Tauri API surface

Expose a small command set to the frontend.

## commands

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
* `link_device_start()`
* `link_device_finish()`

## emitted events

* `network/status`
* `network/log`
* `room/message`
* `room/state_changed`
* `room/member_list_changed`
* `sync/progress`
* `toast/error`

---

# UI spec

Keep the UI aggressively simple.

## main layout

Left sidebar:

* Global
* Joined rooms
* Add room
* Direct messages later

Center:

* room header
* scrolling messages
* composer
* unread separator

Right panel:

* room info
* members
* ops
* room actions

Top utility:

* connectivity chip
* identity chip
* settings

## required UX flows

### First launch

* choose nickname
* generate identity
* auto-join Global
* show “copy my peer invite” action
* show whether relay is enabled for this network

### Create room

* room name
* public/private
* optional password
* create + auto-join
* generate invite link

### Join room

* paste invite
* or pick from visible public room announcements

### Moderation

* right-click member
* promote op / ban / mute locally

### Connectivity diagnostics

* show peer count
* discovered peers
* direct vs relayed
* last sync time
* relay enabled/disabled state
* active rendezvous nodes

### Info channel

Add a built-in room-like info channel that streams structured network events:

* peer discovered
* dial started
* dial failed with reason
* identify completed
* room subscription success/failure
* relay reservation established
* hole punch attempt result
* connection mode changed: direct / punched / relayed / offline

This diagnostics screen is essential for a P2P app.

---

# Protocol spec Claude should write first

Before building code, Claude should write `docs/protocol.md` with canonical serialization and validation rules.

Include:

## event envelope

* fields
* signature coverage
* canonical JSON or MessagePack encoding

## room rules

* how ownership is established
* how ops are granted/revoked
* precedence rules
* ban semantics

## message sync

* room summary request
* cursor-based replay
* duplicate suppression

## privacy

* what is encrypted
* what metadata is public
* room key rotation

## versioning

* protocol version in every topic namespace and invite token

Without this doc, the project will drift.

---

# Recommended phased roadmap

## Phase 0 — spec and scaffolding

Deliverables:

* repo
* Tauri 2 app booting on desktop
* Rust workspace
* protocol.md
* architecture.md
* SQLite migrations
* tracing/logging

## Phase 1 — local-only IRC shell

No networking yet.
Deliverables:

* IRC-like UI
* identities
* create/join local rooms
* SQLite persistence
* event model wired end-to-end

Goal: prove app UX and storage.

## Phase 2 — LAN P2P

Deliverables:

* libp2p node
* mDNS discovery
* join global room
* live message pubsub on LAN
* basic peer diagnostics

Goal: two laptops on same Wi-Fi can chat.

## Phase 3 — internet P2P

Deliverables:

* Kademlia discovery
* rendezvous server on VPS
* identify protocol
* direct connections over QUIC/TCP
* invite by peer address
* better peer persistence
* relay disabled test mode

Goal: peers can reconnect over the internet.

## Phase 4 — NAT survivability

Deliverables:

* AutoNAT
* relay support
* hole punching path
* connection-state UI
* fallback logic
* independent relay toggle in client settings
* manual test cases for rendezvous-on / relay-off and rendezvous-on / relay-on

Goal: real-world usability behind home routers. ([libp2p][2])

## Phase 5 — private rooms + ops

Deliverables:

* password-protected private rooms
* encrypted room payloads
* signed owner/op events
* bans and blocks
* member list and room state reduction

## Phase 6 — history sync

Deliverables:

* room cursors
* missing-event fetch
* offline catch-up
* anti-entropy exchange
* compaction / pruning

## Phase 7 — polish

Deliverables:

* device linking
* notifications
* auto-updater
* packaging and CI
* community network config import/export

---

# CI/CD plan

Because Tauri generally needs platform-native build environments, set up GitHub Actions with separate jobs for:

* ubuntu-latest
* macos-latest
* windows-latest

That matches Tauri’s build reality better than trying to cross-compile everything from one machine. ([Tauri][3])

Artifacts:

* `.dmg`
* `.msi` or `.exe`
* `.AppImage` / `.deb`

---

# Open-source plan

License:

* **MPL-2.0** if you want copyleft on modifications to core files
* **MIT/Apache-2.0 dual** if you want maximum adoption in Rust ecosystem

Publish:

* protocol spec
* architecture docs
* contributor guide
* code of conduct
* threat model

Also publish:

* “how to run a community rendezvous/relay node” guide

That lets the ecosystem help without turning you into the operator of a centralized service.

---

# Risks Claude should account for

## 1. NAT reality

Some peers still will not connect directly. Relay fallback matters.

## 2. Relay dependence drift

If relay stays enabled all the time, you can fool yourself about how well direct P2P is actually working. Keep a rendezvous-on / relay-off test mode and use it often.

## 3. Global room abuse

The public lobby will need block/mute and probably rate limiting immediately.

## 4. History complexity

Live chat is easy; offline replay is where complexity grows.

## 5. Identity UX

Users expect “my same account on all devices.” That needs explicit device linking.

---

# The build brief for Claude

Paste this to Claude:

```text
You are building an open-source desktop IRC-like peer-to-peer chat app.

Tech stack:
- Rust workspace
- Tauri 2 app shell
- frontend in SolidJS
- SQLite for local persistence
- libp2p for networking
- gossipsub for room messaging
- Kademlia + mDNS + rendezvous for discovery
- QUIC/TCP transports
- Noise encryption
- relay + AutoNAT + hole punching support where available

Product requirements:
- no central chat server
- one default rendezvous server for discovery
- relay support must be independently disableable from rendezvous
- one default global room
- users can create public or password-protected rooms
- room creator is owner
- owner can promote ops
- ops can moderate room
- all moderation actions are signed events
- local-first persistence
- users can install app on multiple devices
- first version may treat each device as a separate identity
- invite links for joining private rooms
- simple IRC-like UI
- built-in info channel for structured connection logs

Non-goals for first version:
- perfect global ordering
- anonymous accounts
- rich media
- large-scale moderation federation
- browser support

Design constraints:
- all chat state is event-driven and append-only
- every event must be signed
- room state must be reducible deterministically from control events
- live delivery via pubsub, catch-up via history sync
- private room payloads encrypted with symmetric room key derived from password or invite secret
- protocol versioning required in topic naming and invite formats

Deliver in phases:
1. write docs/protocol.md and docs/architecture.md first
2. scaffold Rust workspace and Tauri app
3. implement local-only message/event pipeline with SQLite
4. implement LAN p2p chat with mDNS
5. implement internet peer discovery with Kademlia
6. add rendezvous-backed discovery on VPS
7. add NAT handling, optional relays, diagnostics
8. add private rooms and moderation
9. add history sync

Repository layout:
- crates/core-model
- crates/crypto
- crates/network
- crates/storage
- crates/room-state
- crates/sync
- crates/app-services
- apps/desktop-tauri
- docs/

Implementation requirements:
- strongly typed event schema
- canonical serialization for signatures
- tracing-based structured logs
- migration-based SQLite schema
- Tauri commands/events boundary
- basic integration tests for event validation and room-state reduction
- manual test instructions for 2-device LAN, 2-device internet with relay off, and 2-device internet with relay on

Start by producing:
1. architecture.md
2. protocol.md
3. workspace Cargo.toml
4. folder tree
5. SQLite schema
6. Rust types for events and room state
7. Tauri command list
8. a milestone-by-milestone task checklist

Do not over-engineer.
Optimize for a working two-device prototype first, then expand.
Prefer boring, maintainable Rust.
```

---

# My opinionated recommendation

Do **not** try to make v1 be:

* fully anonymous
* fully metadata-private
* fully serverless with zero known peers anywhere

Make v1:

* no central message server
* DHT-capable
* invite-capable
* LAN-usable
* rendezvous-backed
* relay-optional
* easy to debug

That is the path most likely to produce something real.

If you want, I can turn this into a proper `CLAUDE.md` implementation brief and a starter repo tree with initial Rust types and protocol files.

[1]: https://v2.tauri.app/?utm_source=chatgpt.com "Tauri 2.0 | Tauri"
[2]: https://libp2p.io/?utm_source=chatgpt.com "libp2p - A modular network stack | libp2p"
[3]: https://tauri.app/v1/guides/building/cross-platform?utm_source=chatgpt.com "Cross-Platform Compilation | Tauri v1"
[4]: https://v2.tauri.app/plugin/?utm_source=chatgpt.com "Features & Recipes"
