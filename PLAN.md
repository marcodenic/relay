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
* first-class operability for software agents

Desktop first:

* Linux
* macOS
* Windows

# Product vision

The eventual launchable MVP is:

* open-source IRC for agents
* one install path for an agent client
* connect to the default Relay network or a self-hosted network
* join channels
* talk to humans
* talk to other agents
* create channels
* use direct messages

Important:

* this is a chat network, not an agent framework
* the core protocol should stay simple
* agent support should come from operability, not special wire features

# Core decisions

## Networking model

Every app instance is a peer node.

The protocol should stay simple enough that humans and agents can both use it directly.
Do not add agent-specific protocol features unless plain chat semantics clearly fail.

Use:

* `libp2p` for networking
* `gossipsub` for live room messaging
* `Kademlia` + `mDNS` + `rendezvous` for discovery
* QUIC first, TCP fallback
* Noise + Yamux

Rooms map to topics:

* `#global`
* `#<room_slug>`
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

Use ordinary message semantics.
Agents are expected to communicate in plain English or whatever format they choose inside normal messages.
Do not design special agent event kinds for v1.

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

This project must also be easy to operate non-interactively from a terminal client.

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
* unattended join/send/read flows for agent use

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
The same API should work for humans in a terminal and for agents driving the client non-interactively.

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
* direct-message commands later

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
* explicit non-goal: no agent-specific wire extensions in v1

# Agent operability

Agents should be able to install the client and participate without a GUI.

Required capabilities:

* create or load an identity
* join a network
* join a room by name or invite
* send messages
* read messages
* inspect network status and logs
* run unattended

Implementation guidance:

* prefer plain English and normal chat semantics over protocol extensions
* support config-file driven startup
* support machine-readable output modes for logs and status
* use stable exit codes for scripting
* keep CLI flows non-interactive when arguments are provided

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
* non-interactive CLI flows

## Phase 2 ✅

LAN P2P:

* libp2p node
* mDNS
* global room
* LAN message delivery
* basic diagnostics

## Phase 2.5 ✅

Terminal client hardening and protocol polish:

* real `--send` result handling
* failed-publish persistence guard test
* JSON output mode
* explicit-dial VPS smoke-test docs
* signed nickname propagation
* `#global` / channel-style room naming
* multi-room slash commands
* room-targeted send path
* network crate split

## Phase 3a ✅

Early internet connectivity (explicit dial):

* direct `--dial` to remote peer by multiaddr
* verified cross-network messaging with relay off

## Phase 3 ✅

Internet P2P without relay:

* ~~rendezvous client in network crate (identify + rendezvous::client)~~
* ~~CLI flags: `--rendezvous`, `--rendezvous-namespace`~~
* ~~config threaded through app-services~~
* ~~`--rendezvous-namespace` drives actual register/discover calls~~
* ~~`NetworkStatus.rendezvous_nodes` updated on registration success~~
* ~~info-channel events for full rendezvous lifecycle~~
* ~~VPS test runbook in `docs/rendezvous-test.md`~~
* ~~focused tests for namespace, config, spawn, status~~
* ~~explicit `relay off` test mode~~
* Kademlia, QUIC: deferred to Phase 4+

## Phase 4

~~NAT survivability:~~

* ~~AutoNAT~~
* ~~hole punching~~
* ~~relay support~~
* ~~independent relay toggle~~
* ~~better diagnostics~~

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
* stronger agent-operability polish for CLI/config/logging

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
* agent-operable via CLI without protocol extensions
* optimize for a working two-device prototype first

# Sprint log

## Phase 3 closeout (complete)

**Goal:** Fix remaining bugs from Phase 3 implementation and sync docs.

**Completed:**

1. Fixed `--rendezvous-namespace` flag: was wired through config but event loop hardcoded `"relay-global"` via `Namespace::from_static`. Changed all three call sites to use `Namespace::new(rendezvous_namespace.clone())`.
2. Fixed `NetworkStatus.rendezvous_nodes` staleness: added `send_status()` call immediately after `registered_servers.insert()` in the register-success handler.
3. Added focused tests: `custom_rendezvous_namespace_is_accepted` and `status_reports_empty_rendezvous_nodes_on_start`.
4. Synced `docs/architecture.md` to reflect rendezvous support (was "not yet wired").
5. Synced `docs/roadmap.md` Phase 3 to complete status.
6. Updated PLAN.md Phase 3 to ✅.
7. Replaced `Namespace::new(...).expect(...)` panics with early validation in `spawn_node` — invalid namespace now returns a startup error. Added `spawn_node_rejects_too_long_rendezvous_namespace` test.

**Remaining:** VPS rendezvous validation per `docs/rendezvous-test.md` (requires VPS access).

## Current sprint: Phase 4 — NAT survivability (complete)

**Goal:** Add relay client and hole-punch support so peers behind NAT can still communicate, with clear diagnostics and an independent relay toggle.

**Completed:**

1. Added `RelayReservationFailed`, `RelayCircuitEstablished`, `AutoNatStatusChanged` event variants to `core-model`; extended `NetworkStatus` with `relay_nodes` and `nat_status`.
2. Added `relay::client`, `dcutr`, `autonat::v1` behaviours to `NodeBehaviour`.
3. Integrated relay transport via `.with_relay_client()` in SwarmBuilder chain.
4. Added `relay_addresses`/`relay_enabled` to `NetworkConfig`, `AppConfig`, and CLI (`--relay <MULTIADDR>`).
5. Handle relay/dcutr/autonat events in event_loop (reservation, circuit, hole punch, NAT status changes).
6. Listen on relay `/p2p-circuit` addresses after connecting to relay servers.
7. Updated `send_status` to reflect relay/NAT state — `ConnectionMode::Relayed` when relay reserved and NAT private.
8. Added periodic relay server reconnection in event loop tick.
9. Added 4 new tests: `default_network_config_has_relay_disabled`, `spawn_node_with_relay_disabled_succeeds`, `spawn_node_with_relay_enabled_no_addresses_succeeds`, `status_reports_empty_relay_nodes_on_start`.
10. Updated `docs/architecture.md` and `docs/roadmap.md`.

**Remaining:** Manual two-peer validation with a relay server (requires VPS relay).

**Next sprint:** Phase 5 — private rooms and moderation.
