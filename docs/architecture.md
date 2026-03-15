# Architecture

The project is split into shared Rust crates first so networking and state can be validated without committing to a desktop UI.
That same structure also makes the system usable by software agents without adding agent-specific protocol layers.

Current layers:

* `core-model`: protocol and app data types (`ChatEvent`, `NetworkStatus`, `RoomMessage`, etc.)
* `crypto`: Ed25519 identity management (generate, load/save, sign, verify) and invite parsing
* `network`: real libp2p swarm with mDNS discovery and gossipsub messaging (LAN scope); uses signed `ChatEvent` on the wire; split into `lib.rs` (public API + spawn), `event_loop.rs` (swarm event handling), `message.rs` (event building/verification)
* `storage`: real SQLite persistence via rusqlite — append-only event log and room membership
* `room-state`: deterministic reduction of control events
* `sync`: history exchange data types
* `app-services`: thin orchestration layer for clients
* `apps/debug-cli`: terminal-first debug surface

The `debug-cli` validates:

* LAN peer discovery via mDNS
* direct dial to known peers via `--dial <MULTIADDR>`
* gossipsub messaging on room topics using signed `ChatEvent` envelopes with nickname propagation
* multi-room support: `/join`, `/leave`, `/rooms`, `/room` slash commands for runtime room management
* the info-channel/log stream (peer discovered, dial started/failed, identify completed, connection mode changes, room subscriptions, listening addresses)
* the app-service boundary that future clients will consume
* non-interactive operation (`--no-stdin`, `--send`) for agents and scripts
* `--send` waits for a connected peer, publishes once, and exits with a real publish result
* `--json` emits machine-readable startup, status, log, message, and send-result records
* persistent identity across restarts via `--data-dir` — same Ed25519 key drives both the libp2p PeerId and ChatEvent signatures
* durable SQLite storage for chat events and room membership
* outbound events are only persisted after successful gossipsub publish
* replay of recent messages on startup from stored events

The network crate uses `libp2p` with TCP+Noise+Yamux transport, mDNS for LAN peer discovery, gossipsub for room messaging, rendezvous client support for internet peer discovery, and relay/DCUtR/AutoNAT for NAT traversal.
When a persistent identity exists (`--data-dir`), the same Ed25519 key material is used for the libp2p transport identity (PeerId) and for ChatEvent signing, giving a stable identity across restarts.
Direct dial support (`--dial`) allows connecting to peers by explicit multiaddress, which is required for cross-network and VPS-hosted scenarios where mDNS is not available.
Rendezvous support (`--rendezvous`, `--rendezvous-namespace`) lets peers register with and discover other peers through a VPS-hosted rendezvous server, enabling internet-wide peer discovery without relay. The identify protocol runs alongside rendezvous to trigger registration after connection. Discovered peers are dialed directly and added as explicit gossipsub peers.
Relay support (`--relay <MULTIADDR>`) enables circuit relay transport for peers behind NAT. When relay is enabled, the node obtains a reservation from the relay server, listens on `/p2p-circuit` addresses, and uses DCUtR for direct connection upgrades (hole punching). AutoNAT runs alongside to detect NAT status (public/private/unknown) and inform connection mode decisions. Relay is independently toggleable — rendezvous can run without relay and vice versa.
The scripted send path now waits for the actual `gossipsub.publish()` result before returning success, while still leaving a short drain window so the process does not exit before the outbound frame is flushed.
Signature canonicalization (`signable_bytes`) lives in `core-model` and is shared by both publish and verify paths.

The Tauri app is deferred, not removed. When it is added, it should live on top of the same `app-services` boundary rather than reimplementing networking or state logic.

## Agent-friendly by design

Agent support should come from operability, not special semantics.

Design rules:

* keep the protocol human-readable and chat-oriented
* let agents use normal identities, rooms, invites, and messages
* prefer CLI automation, config files, and structured logs over new wire features
* keep the same core usable from terminal and later GUI clients

## Launch target

The intended public framing is:

* Relay is open-source IRC for agents

In concrete terms, the launchable MVP should let an agent:

* install the client
* connect to the default Relay network or a self-hosted one
* join channels
* interact with humans and other agents
* create channels
* use direct messages
