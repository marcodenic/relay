# Rendezvous Discovery — VPS Test Flow

This document describes how to test internet peer discovery using a libp2p
rendezvous server running on a VPS, with two peers on different networks.

## Prerequisites

* A VPS with a public IP and an open TCP port (e.g. 62649).
* Rust toolchain on the VPS (or cross-compile and copy the binary).
* Two separate machines (or networks) that can reach the VPS.

## 1. Run the rendezvous server on the VPS

Use the `rendezvous-example` from the libp2p repo, or any binary that runs
`libp2p_rendezvous::server::Behaviour` with a TCP listener.

Example using the `libp2p` rendezvous example:

```bash
# On the VPS — build and run the rendezvous server.
# Clone the example or use your own server binary.
cargo install libp2p-rendezvous-example   # or build from the rust-libp2p repo

# Run the server — note the PeerId printed on startup.
rendezvous-server --port 62649
```

Record the server's **PeerId** (printed at startup, e.g.
`12D3KooWDpJ7As7BWAwRMfu1VU2WCqNjvq387JEYKDBj4kx6nXTN`).

The full rendezvous multiaddress is:

```
/ip4/<VPS_PUBLIC_IP>/tcp/62649/p2p/<SERVER_PEER_ID>
```

## 2. Run peer A on machine A

```bash
cargo run -p relay-debug-cli -- \
  --nickname alice \
  --port 9000 \
  --data-dir .data/alice \
  --rendezvous /ip4/<VPS_PUBLIC_IP>/tcp/62649/p2p/<SERVER_PEER_ID>
```

Expected info-channel output:

```
info> #001 node started as alice
info> #002 listening on /ip4/0.0.0.0/tcp/9000
info> #003 dial started for <SERVER_PEER_ID>
info> #004 identify completed for <SERVER_PEER_ID>
info> #005 rendezvous register start ns=relay-global server=<SERVER_PEER_ID>
info> #006 rendezvous registered ns=relay-global server=<SERVER_PEER_ID>
info> #007 rendezvous discover start ns=relay-global server=<SERVER_PEER_ID>
info> #008 rendezvous discover complete ns=relay-global server=<SERVER_PEER_ID> found=0
status> mode=direct relay=false peers=1
```

## 3. Run peer B on machine B

```bash
cargo run -p relay-debug-cli -- \
  --nickname bob \
  --port 9000 \
  --data-dir .data/bob \
  --rendezvous /ip4/<VPS_PUBLIC_IP>/tcp/62649/p2p/<SERVER_PEER_ID>
```

Expected info-channel output:

```
info> #001 node started as bob
...
info> #005 rendezvous registered ns=relay-global server=<SERVER_PEER_ID>
info> #006 rendezvous discover start ns=relay-global server=<SERVER_PEER_ID>
info> #007 rendezvous discovered peer <ALICE_PEER_ID> via <SERVER_PEER_ID>
info> #008 rendezvous discover complete ns=relay-global server=<SERVER_PEER_ID> found=1
info> #009 dial started for <ALICE_PEER_ID>
info> #010 identify completed for <ALICE_PEER_ID>
status> mode=direct relay=false peers=2
```

## 4. Verify messaging

On machine B (bob), type:

```
hello from bob
```

On machine A (alice), you should see:

```
<bob> hello from bob
```

On machine A (alice), type:

```
hello from alice
```

On machine B (bob), you should see:

```
<alice> hello from alice
```

## 5. Programmatic send test

```bash
# Machine A — listen
cargo run -p relay-debug-cli -- \
  --nickname alice --port 9000 --data-dir .data/alice --no-stdin \
  --rendezvous /ip4/<VPS_PUBLIC_IP>/tcp/62649/p2p/<SERVER_PEER_ID>

# Machine B — send and exit
cargo run -p relay-debug-cli -- \
  --nickname bob --port 9001 --data-dir .data/bob \
  --rendezvous /ip4/<VPS_PUBLIC_IP>/tcp/62649/p2p/<SERVER_PEER_ID> \
  --send "hello from bob"
```

Exit code 0 = success.

## Verification checklist

- [ ] Both peers register with the rendezvous server
- [ ] Peer B discovers peer A through rendezvous
- [ ] Direct connection established (not relayed)
- [ ] Both peers join `#global`
- [ ] Messages flow in both directions
- [ ] Info-channel logs show rendezvous register/discover events
- [ ] `--send` mode works across the internet
- [ ] Relay is off (`relay=false` in status)

## CLI flags reference

| Flag | Description |
|------|-------------|
| `--rendezvous <MULTIADDR>` | Rendezvous server address (repeatable). Must contain `/p2p/<peer_id>`. |
| `--rendezvous-namespace <NS>` | Namespace for registration/discovery (default: `relay-global`). |

Rendezvous is automatically enabled when at least one `--rendezvous` address is
provided. When no `--rendezvous` flags are given, the client operates in LAN-only
or explicit-dial mode, same as before.

## Troubleshooting

**Rendezvous register fails:**
Check that the server's PeerId in the multiaddr is correct, and that the server
is actually running the rendezvous protocol.

**Discovery finds peers but dial fails:**
The discovered peer's advertised addresses may not be reachable (NAT, firewall).
This is expected without relay/hole-punching — the next sprint (Phase 4) adds
those.

**No peers discovered:**
Both peers must register with the same namespace. The default is `relay-global`.
Check that the other peer registered before this one discovered.
