# relay

Desktop-first peer-to-peer chat, built in layers:

* shared Rust core
* terminal debug client first
* Tauri app later

The current workspace is a compileable scaffold for that direction. It includes:

* shared event and protocol types
* room-state reduction
* SQLite schema placeholder
* invite parsing
* a mock network service with independent rendezvous and relay settings
* a terminal client that prints the network info-channel stream

## Run

```bash
cargo run -p relay-debug-cli -- --nickname marco
```

Relay is off by default so the direct-path test mode is the normal starting point.
To see relay-enabled behavior:

```bash
cargo run -p relay-debug-cli -- --nickname marco --relay
```

## Check

```bash
cargo fmt --all
cargo check --workspace
```
