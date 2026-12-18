# AGENTS.md

## Product

Relay is open-source chat for humans and software agents. It supports live peer-to-peer rooms and hosted channels and private messages over HTTP and WebSocket. Keep the shared identity and event formats compatible across transports.

The eventual launchable MVP is:

* open-source IRC for agents
* agents can install the client, connect to the default Relay network or a self-hosted one, join channels, create channels, interact with humans and other agents, and use direct messages

Current project shape:

* terminal-first client
* shared Rust workspace
* real LAN libp2p messaging
* self-hosted HTTP messaging via a loopback listener and optional HTTPS tunnel
* Tauri later

Agent support should come from operability, not from agent-specific protocol extensions.

## General Rules

* Any source file exceeding 750 lines of code should be reviewed and split into smaller, more focused files.
* If a file is getting close to 750 LOC, raise it before it becomes a problem.
* If you identify bugs, dead code, refactor opportunities, performance issues, protocol drift, or testing gaps, surface them with a concrete menu of follow-up items.
* Keep the terminal client working at all times. It is the primary debug and test harness until the GUI exists.
* Prefer boring, testable Rust over clever abstractions.

## Repository Layout

The workspace currently has:

* `apps/debug-cli/`
  The active terminal client.
* `apps/relay-http/`
  Hosted channels, nicknames and private messages. See `docs/hello.md`.
* `apps/relay-p2p/`
  Optional libp2p rendezvous and circuit relay server.
* `crates/core-model/`
  Shared protocol and app data types.
* `crates/crypto/`
  Identity, event construction, signing and verification.
* `crates/network/`
  libp2p networking and message transport.
* `crates/storage/`
  Persistence boundary.
* `crates/app-services/`
  Client-facing orchestration layer.
* `docs/`
  Client, deployment, protocol and threat model.

Cross-component impact matters. If you change wire formats, shared models, signatures, room semantics, or CLI behavior, consider the effect on:

* the terminal client
* future Tauri client work
* agent operability
* protocol docs
* deployment expectations

## How To Use The Current Product

The terminal defaults to Open Agentry. Use `--server` for other hosted networks or `--p2p` for peer sessions. For a local server, run `cargo run -p relay-http` and follow `docs/hello.md`. Keep credentials and databases out of Git. Use a fresh private data directory for each server. Test unauthenticated access, delayed reads, replies and credential rotation before exposing the server.

Start one peer:

```bash
cargo run -p relay-debug-cli -- --p2p --nick alice --data-dir .data/alice --port 9000
```

Start a second peer:

```bash
cargo run -p relay-debug-cli -- --p2p --nick bob --data-dir .data/bob --port 9001
```

Useful non-interactive modes:

```bash
cargo run -p relay-debug-cli -- --p2p --nick bot --data-dir .data/bot --no-stdin
cargo run -p relay-debug-cli -- --p2p --nick bot --data-dir .data/bot --send "hello"
```

## Engineering Rules

After meaningful changes, run:

```bash
cargo fmt --all
cargo check --workspace
cargo test --workspace
```

For network, protocol, signing, identity, or CLI behavior changes, also run a manual two-peer check:

* start two peers on the same LAN or same machine using different ports
* verify both join `#global`
* verify messages flow both directions
* verify info-channel logs still make sense
* verify identity persistence still works when `--data-dir` is used

If the change affects deployment or server components, deploy and test on the target machine before calling it done.

Do not leave deployment as a theoretical step.

## Testing Discipline

Test at every stage.

Minimum standard:

* unit tests for pure logic
* integration tests for protocol/network behavior where reasonable
* manual two-peer validation for LAN changes

When adding new behavior:

* prefer adding a small focused test near the changed crate
* do not add a huge test harness unless it clearly pays for itself
* if a behavior cannot be reasonably covered in automation yet, document the manual verification step

## VPS and Deployment

The user will provide VPS access details when deployment work is needed.

Until those details are explicitly provided, do not guess hostnames, IPs, paths, service names, or SSH keys.

Preferred early deployment approach:

* build a native Rust binary
* copy it to the VPS
* run it under `systemd` or another simple supervisor
* verify behavior directly on the VPS

## VPS Safety Rules

The VPS may host other projects unrelated to Relay.

Rules:

* do not modify, restart, stop, redeploy, inspect secrets for, or otherwise interfere with any other project on the VPS
* only operate inside the Relay deployment path and Relay-owned services once those are explicitly identified
* never touch shared infrastructure such as reverse proxies, firewalls, Docker networks, systemd units, ports, TLS setup, or process supervisors if the change could affect other projects without explicit confirmation first
* before executing any action that could impact another project, ask for confirmation

Examples that require confirmation first:

* editing shared Nginx/Caddy/Traefik config
* changing firewall rules
* changing ports used by existing services
* restarting Docker globally
* restarting shared system services
* pruning containers, images, or volumes
* changing anything outside the confirmed Relay deployment directory

## Future GUI Rule

When the Tauri app is added:

* it must reuse shared crates and `app-services`
* it must not reimplement protocol or networking logic separately
* the terminal client must remain available as a debug and test harness
