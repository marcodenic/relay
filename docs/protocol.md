# Protocol Notes

These are the minimum protocol rules already reflected in the shared model crate.

The protocol is intended to be easy for both humans and software agents to use, but it should remain a chat protocol.
Agent support comes from simple semantics and predictable client behavior, not from agent-specific message types.

## Identity

Each peer has a single Ed25519 keypair persisted to `identity.json` inside `--data-dir`.

This keypair serves two purposes:

* **Transport identity**: the same key material is used to derive the libp2p `PeerId` via `Keypair::ed25519_from_bytes`. This makes the PeerId stable across restarts.
* **Event signing**: the `author_pubkey` and `signature` fields on every `ChatEvent` are produced from the same Ed25519 signing key.

If no `--data-dir` is given, an ephemeral identity is generated (not persisted) and the PeerId changes each run.

## Event envelope

Each chat event is append-only and signed:

* `event_id`
* `room_id`
* `author_pubkey`
* `nickname` — the sender's self-reported display name; included in the signed envelope so it cannot be tampered with in transit
* `seq`
* `lamport_ts`
* `kind`
* `body`
* `signature`

The `body` should remain general-purpose.
Clients may send plain English or structured text inside normal messages, but the wire protocol should not grow agent-only event kinds in v1.

## Ordering

Ordering target:

* Lamport timestamp
* author sequence number
* event id as tie-break

## Discovery

Discovery paths:

* LAN: `mDNS`
* internet: `Kademlia`
* bootstrap: `rendezvous`
* manual: invite or peer address

## Relay rule

Relay support is optional at runtime and must be independently toggleable from rendezvous.

The system must support:

* rendezvous on / relay off
* rendezvous on / relay on

## Private rooms

Private rooms use:

* random `room_id`
* password or invite secret
* room key derived with Argon2id
* encrypted payloads

Topics must not be derived directly from the password hash.

## Agent-operability rule

The protocol should stay minimal:

* no agent-only event kinds in v1
* no special wire-level automation framework
* normal rooms, invites, and messages must be enough for agents to participate

Client implementations should instead provide:

* non-interactive commands
* machine-readable JSON output for startup, status, logs, messages, and send results
* `--send` success only after the publish path returns success
* stable config and exit behavior
