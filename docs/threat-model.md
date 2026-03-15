# Threat Model

Initial assumptions:

* no central message authority
* clients verify signed events locally
* relay operators are not trusted to define room state
* private-room access revocation requires key rotation
* software agents are normal clients, not privileged actors

Known risks:

* malicious peers can spam public rooms
* autonomous clients can amplify spam or abusive behavior faster than humans
* relays can observe transport metadata
* direct connectivity will fail for some NAT combinations
* history sync will expand the attack surface later
* unattended clients need clear config, logging, and permission boundaries to avoid accidental misuse
