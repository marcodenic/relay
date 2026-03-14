# Architecture

The project is split into shared Rust crates first so networking and state can be validated without committing to a desktop UI.

Current layers:

* `core-model`: protocol and app data types (`ChatEvent`, `NetworkStatus`, `RoomMessage`, etc.)
* `crypto`: invite parsing and future key helpers
* `network`: real libp2p swarm with mDNS discovery and gossipsub messaging (LAN scope)
* `storage`: SQLite schema and persistence boundary
* `room-state`: deterministic reduction of control events
* `sync`: history exchange data types
* `app-services`: thin orchestration layer for clients
* `apps/debug-cli`: terminal-first debug surface

The `debug-cli` validates:

* LAN peer discovery via mDNS
* gossipsub messaging on the global room topic
* the info-channel/log stream (peer discovered, connection mode changes, room subscriptions)
* the app-service boundary that future clients will consume

The network crate uses `libp2p` with TCP+Noise+Yamux transport, mDNS for LAN peer discovery, and gossipsub for room messaging. Relay and rendezvous are not yet wired.

The Tauri app is deferred, not removed. When it is added, it should live on top of the same `app-services` boundary rather than reimplementing networking or state logic.
