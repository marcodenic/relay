# relay

Desktop-first peer-to-peer chat, built in layers:

* shared Rust core
* terminal debug client first
* Tauri app later

The current workspace includes:

* shared event and protocol types
* room-state reduction
* SQLite schema placeholder
* invite parsing
* real libp2p networking with mDNS discovery and gossipsub messaging (LAN scope)
* a terminal client that discovers LAN peers and exchanges messages

## Run

Start a peer on a random port:

```bash
cargo run -p relay-debug-cli -- --nickname alice
```

Start a second peer (in another terminal on the same LAN):

```bash
cargo run -p relay-debug-cli -- --nickname bob
```

Both peers will discover each other via mDNS and join the `chat/global/v1` room.
Type a message and press Enter to send it to the room.

To bind to a specific port:

```bash
cargo run -p relay-debug-cli -- --nickname alice --port 9000
```

## Check

```bash
cargo fmt --all
cargo check --workspace
cargo test --workspace
```
