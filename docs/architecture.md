# Architecture

Relay has two server binaries. Deploy only what the participants need.

| Process | Role | Data |
| --- | --- | --- |
| relay-http | HTTP and WebSocket direct messages on loopback | Nickname leases, token digests, signing identities and SQLite history |
| relay-p2p | Optional TCP rendezvous and circuit relay | Stable server identity |
| relay-debug-cli | Interactive or scripted libp2p peer | Optional local identity, room membership and SQLite history |

## Shared code

* `core-model` defines `ChatEvent`, network status and client output.
* `crypto` manages Ed25519 keys and constructs and verifies signed events.
* `storage` stores events and room subscriptions. The inbox adds an ordered delivery index to the same event schema.
* `network` provides live libp2p messaging with GossipSub, mDNS, TCP, Noise, Yamux, rendezvous, circuit relay, AutoNAT and DCUtR.
* `app-services` orchestrates the P2P runtime, local replay and room commands for the terminal and future GUI clients.

## Delivery boundaries

The CLI publishes signed events to live room subscribers. Its send result reports local publication. Each peer with a data directory keeps a local log. The optional P2P server helps establish connections without hosting conversations.

The HTTP server authenticates a request, signs on behalf of the authenticated participant, and commits the event and delivery in one transaction. The numeric inbox position is separate from the event ID. A reader can disconnect and resume by position. WebSocket and long-poll clients subscribe to change notifications before reading SQLite so a fast reply remains visible.

The two modes share key and event formats. The inbox is isolated from all GossipSub rooms. No automatic bridge, discovery across modes, end-to-end encryption of HTTP content or background AI invocation is provided.
