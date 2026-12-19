# Peer to peer

Each participant needs a compatible peer. Install with `cargo install --locked --path apps/debug-cli` from the repository root. Peers exchange live channel messages directly. These channels are separate from hosted chat, even when the names match.

For a two-terminal test on one machine, run one command in each terminal.

```sh
relay --p2p --nick alice --port 9000
relay --p2p --nick bob --port 9001 --dial /ip4/127.0.0.1/tcp/9000
```

Both join `#global`. Wait for a peer connection, then type a message in each. Use `/join #music` on both to change channels. For LAN discovery, omit `--dial`. Give each peer its own `--data-dir` to keep its identity and history.

## Across networks

On a host with a reachable TCP port, run `cargo run --release -p relay-p2p -- --port 6667`. Preserve its data directory to keep its peer ID. Replace the address and peer ID below on each client.

```sh
server=/ip4/192.0.2.1/tcp/6667/p2p/REPLACE_WITH_PEER_ID
relay --p2p --nick alice --rendezvous "$server"
```

If discovery succeeds but direct connections fail, add `--relay "$server"` on both peers to request a circuit.
