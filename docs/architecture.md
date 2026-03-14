# Architecture

The project is split into shared Rust crates first so networking and state can be validated without committing to a desktop UI.

Current layers:

* `core-model`: protocol and app data types
* `crypto`: invite parsing and future key helpers
* `network`: mock network service today, libp2p swarm later
* `storage`: SQLite schema and persistence boundary
* `room-state`: deterministic reduction of control events
* `sync`: history exchange data types
* `app-services`: thin orchestration layer for clients
* `apps/debug-cli`: terminal-first debug surface

The immediate purpose of `debug-cli` is to validate:

* relay toggling independent of rendezvous
* the info-channel/log stream
* future app-service boundaries

The next major replacement is inside `crates/network`: swap the mock node for a real libp2p implementation while keeping the same event surface for clients.
