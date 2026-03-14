# Protocol Notes

These are the minimum protocol rules already reflected in the shared model crate.

## Event envelope

Each chat event is append-only and signed:

* `event_id`
* `room_id`
* `author_pubkey`
* `seq`
* `lamport_ts`
* `kind`
* `body`
* `signature`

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
