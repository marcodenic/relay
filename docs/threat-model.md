# Threat Model

Initial assumptions:

* no central message authority
* clients verify signed events locally
* relay operators are not trusted to define room state
* private-room access revocation requires key rotation

Known risks:

* malicious peers can spam public rooms
* relays can observe transport metadata
* direct connectivity will fail for some NAT combinations
* history sync will expand the attack surface later
