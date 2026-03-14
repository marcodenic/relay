# Roadmap

## Phase 0

* compileable workspace
* terminal debug client
* shared types
* docs

## Phase 1

* local event pipeline
* SQLite persistence
* room-state tests

## Phase 2 (current)

* ~~replace mock network with libp2p LAN messaging~~
* ~~expose network events through the same app-service boundary~~
* ~~mDNS peer discovery~~
* ~~gossipsub on `chat/global/v1`~~
* ~~stdin message sending in debug-cli~~
* two LAN peers can discover each other and exchange messages

## Phase 3

* add rendezvous-backed internet discovery
* keep relay-off mode as a required test path

## Phase 4

* add relay and hole-punch handling
* keep diagnostics visible

## Phase 5

* add the Tauri desktop app
* reuse shared crates and app-services
* keep the terminal client as a debugging and test harness
