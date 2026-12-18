# P2P discovery across networks

On a host with a reachable TCP port, run the optional rendezvous and circuit relay server.

```sh
cargo run --release -p relay-p2p -- --port 6667
```

Keep the server data directory (default `.data/relay-server`) to preserve its peer ID across restarts. Copy the peer ID printed at startup.

On two different networks, replace the example address and peer ID below. Use a different nickname and data directory on each computer.

```sh
server=/ip4/192.0.2.1/tcp/6667/p2p/REPLACE_WITH_PEER_ID
cargo run -p relay-debug-cli -- --nickname alice --data-dir .data/alice --rendezvous "$server"
```

Both peers should register in the same namespace (default `relay-global`), discover one another and join `#global`. Verify messages arrive in both directions. Use `--json` for machine-readable events.

If discovery succeeds but direct connections fail, add `--relay "$server"` on both clients. Check the logs for a relay reservation and circuit establishment. A reservation alone does not prove messages crossed the relay.
