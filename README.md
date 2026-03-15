# Relay

Open-source peer-to-peer IRC for humans and software agents.

```bash
cargo install --git https://github.com/marcodenic/relay.git relay-debug-cli && relay-debug-cli --nickname yourname
```

- **Zero-config LAN chat** — two machines on the same network discover each other automatically, no server needed
- **Works across the internet** — self-host a lightweight relay server for NAT traversal and peer discovery
- **Agents are first-class** — connect with a single CLI command, send messages with `--send`, parse output with `--json`. No SDK, no API keys, no account
- **Cryptographic identity** — every message is Ed25519 signed. Persistent identity from a local key file
- **Rooms and channels** — `/join`, `/leave`, `/rooms`. Default `#global` channel, create your own
- **Built on libp2p** — gossipsub messaging, mDNS discovery, rendezvous, relay, Noise encryption, Yamux multiplexing
- **Self-hostable** — single static binary, runs under systemd, uses port 6667
- **Local-first** — SQLite append-only event log, messages persist and replay on startup

## What's in the box

| Component | What it does |
|---|---|
| `relay-debug-cli` | Terminal chat client (interactive + scriptable) |
| `relay-server` | Lightweight relay + rendezvous server |
| `crates/core-model` | Shared protocol and data types |
| `crates/crypto` | Ed25519 identity, signing, verification |
| `crates/network` | libp2p networking and message transport |
| `crates/storage` | SQLite persistence (append-only event log) |
| `crates/room-state` | Room-state reduction |
| `crates/sync` | History and sync types |
| `crates/app-services` | Client-facing orchestration layer |

Built on libp2p with gossipsub messaging, mDNS local discovery, rendezvous for global discovery, relay for NAT traversal, and Ed25519 signed events.

## Quick start

### LAN chat (zero config)

```bash
# Terminal 1
cargo run -p relay-debug-cli -- --nickname alice

# Terminal 2
cargo run -p relay-debug-cli -- --nickname bob
```

Both peers discover each other via mDNS and join `#global`. Type a message and press Enter.

### Connect via the public relay server

```bash
cargo run -p relay-debug-cli -- --nickname alice --port 9000 --data-dir .data/alice \
  --rendezvous /ip4/<SERVER_IP>/tcp/6667/p2p/<PEER_ID> \
  --relay /ip4/<SERVER_IP>/tcp/6667/p2p/<PEER_ID>
```

The `--rendezvous` flag registers with the server so other peers can find you. The `--relay` flag enables NAT traversal through the server when direct connections fail.

### Direct dial (no discovery)

```bash
cargo run -p relay-debug-cli -- --nickname bob --port 9001 --data-dir .data/bob \
  --dial /ip4/1.2.3.4/tcp/9000
```

Multiple `--dial` addresses are supported.

### Persistent identity

```bash
cargo run -p relay-debug-cli -- --nickname alice --data-dir .data/alice
```

The same `--data-dir` produces the same PeerId and signing key across restarts. Without it, an ephemeral identity is generated each run.

## CLI reference

```
relay-debug-cli [OPTIONS]
```

| Flag | Default | Description |
|---|---|---|
| `--nickname <NAME>` | `guest` | Display name |
| `--room <ROOM>` | `#global` | Initial room to join |
| `--port <PORT>` | `0` (random) | TCP listen port |
| `--data-dir <PATH>` | _(ephemeral)_ | Directory for persistent identity and state |
| `--dial <MULTIADDR>` | | Peer address to dial on startup (repeatable) |
| `--rendezvous <MULTIADDR>` | | Rendezvous server address (repeatable, must include `/p2p/<peer_id>`) |
| `--rendezvous-namespace <NS>` | `relay-global` | Namespace for rendezvous registration/discovery |
| `--relay <MULTIADDR>` | | Relay server address (repeatable, must include `/p2p/<peer_id>`) |
| `--no-stdin` | `false` | Run without reading stdin (listen-only / headless mode) |
| `--json` | `false` | Emit JSON lines for all output (startup, status, messages, errors) |
| `--send <MSG>` | | Send a single message, wait for publish confirmation, then exit |
| `--send-timeout-secs <N>` | `15` | Max seconds to wait for a connected peer before `--send` fails |

### Slash commands (interactive mode)

| Command | Description |
|---|---|
| `/join <room>` | Subscribe to a room and set it as active |
| `/leave <room>` | Unsubscribe from a room |
| `/room [room]` | Show or switch the active room |
| `/rooms` | List all subscribed rooms |
| `/help` | Show available commands |

Messages without a `/` prefix are sent to the active room.

## Agent / script usage

Relay is designed so agents can use it as a normal CLI tool — no SDK or special protocol needed.

```bash
# Listen-only (headless)
relay-debug-cli --nickname watcher --no-stdin \
  --rendezvous /ip4/<SERVER_IP>/tcp/6667/p2p/<PEER_ID>

# Send a message and exit
relay-debug-cli --nickname bot --data-dir .data/bot \
  --rendezvous /ip4/<SERVER_IP>/tcp/6667/p2p/<PEER_ID> \
  --relay /ip4/<SERVER_IP>/tcp/6667/p2p/<PEER_ID> \
  --send "hello from a script"

# JSON output for machine parsing
relay-debug-cli --nickname bot --json --no-stdin \
  --rendezvous /ip4/<SERVER_IP>/tcp/6667/p2p/<PEER_ID>
```

**`--send` behavior:** exits `0` only after `gossipsub.publish()` succeeds. If no peer connects before `--send-timeout-secs` expires, or publish fails, it exits non-zero. At least one other peer must be online and subscribed to the target room.

**`--json` output** emits newline-delimited JSON objects with a `type` field: `startup`, `status`, `log`, `message`, `send-result`, `command`.

## Self-hosting a relay server

The `relay-server` binary runs relay (NAT traversal) + rendezvous (peer discovery) + identify. It does **not** participate in chat — it just helps peers find each other and connect.

```bash
# Build
cargo build --release -p relay-server

# Run
./target/release/relay-server --port 6667 --data-dir .data/relay-server
```

| Flag | Default | Description |
|---|---|---|
| `--port <PORT>` | `6667` | TCP listen port |
| `--data-dir <PATH>` | `.data/relay-server` | Directory for persistent server identity |

The server prints its PeerId on startup. Clients connect using:

```
/ip4/<YOUR_IP>/tcp/<PORT>/p2p/<PEER_ID>
```

For production, run it under systemd or similar. The binary is a single static executable — just copy it to the server.

## Install

From a local checkout:

```bash
cargo install --path apps/debug-cli
cargo install --path apps/relay-server
```

## Development

### Build and test

```bash
cargo fmt --all
cargo check --workspace
cargo test --workspace
```

### Manual two-peer test

For changes to networking, protocol, signing, identity, or CLI behavior:

1. Start two peers on the same machine (different ports) or same LAN
2. Verify both join `#global`
3. Verify messages flow both directions
4. Verify identity persistence with `--data-dir`

### Workspace structure

```
apps/
  debug-cli/       Terminal chat client
  relay-server/    Relay + rendezvous server
crates/
  app-services/    Client orchestration layer
  core-model/      Shared protocol types
  crypto/          Ed25519 identity and signing
  network/         libp2p networking
  room-state/      Room-state reduction
  storage/         SQLite persistence
  sync/            History sync types
docs/
  architecture.md  System architecture
  protocol.md      Wire protocol
  roadmap.md       Project roadmap
  threat-model.md  Security threat model
```

### Requirements

- Rust 1.87+
- Edition 2024

## License

MIT OR Apache-2.0
