# Linux team signing over the local endpoint

This protocol lets a trusted client in the same Linux account ask an active custody
session for one signature over a team message, under the
[team signing contract](TEAM-SIGNING.md). It also places the organization root key
in the Linux account store. It reuses the
[endpoint locator and listener](LINUX-CUSTODY-IPC.md#candidate-independent-verifier-rendezvous)
and leaves the [endpoint proof](LINUX-ENDPOINT-PROOF.md) frames and the 112-byte
[control frame](LINUX-CUSTODY-IPC.md#fixed-control-frame) unchanged. Nothing here is
implemented yet; it is written for review first.

## Authority

The requester is any live process of the provisioned account that passes the
listener's existing peer checks: stable UID and GID equal to the profile's, the
connected socket's kernel peer, and the exact `SCM_CREDENTIALS` sender on every
message. Account eligibility authorizes a signature over a message in the session's
table and nothing else: not unlock, close, reopen, recovery, enrollment proofs or
any other domain.

That is the same boundary as the rest of the custody: same-account processes and
the endpoint administrator are trusted, and a trusted process can proxy another's
request. The tables are correctness inside the binary. A signature proves the key at
the checked instant, not a person's approval; the trusted client obtains the
bootstrap's terminal confirmations before it asks.

## Rendezvous

The client starts with the credential ID of the key it needs. It opens and retains its
own `CurrentAdmission` for that ID, derives the locator
`state/endpoints-v1/<credential_id>` and connects once, exactly as the independent
verifier does. The locator carries no authority.

The first packet on an accepted connection selects the protocol by its first eight
bytes: `VVEP01` and two zero bytes for an endpoint proof, `VVTS01` and two zero bytes
for a signature. Anything else closes the connection. The custodian receives with a
buffer larger than the longest request and refuses data or control truncation,
descriptors and unknown ancillary records, under the
[endpoint proof's transport obligations](LINUX-ENDPOINT-PROOF.md#one-attempt-two-public-frames).

## Frames

Both frames start with this 16-byte header:

| Bytes | Value |
|---|---|
| 0–7 | `VVTS01` followed by two zero bytes |
| 8 | Team-signing version 1 |
| 9 | Kind: request 1, signature 2 |
| 10 | Sender role: client 1, custodian 2 |
| 11 | Purpose code from the [team signing tables](TEAM-SIGNING.md#allowed-messages) |
| 12–13 | Zero |
| 14–15 | Payload length, unsigned 16-bit big endian |

A **request** is kind 1, role 1, followed by the message, whose length the header
states: 82 to 274 bytes in all. The purpose code must name the message's own domain
under [dispatch](TEAM-SIGNING.md#dispatch); a code that names another message
refuses even if the bytes would decode under that one.

A **signature** is exactly 80 bytes: kind 2, role 2, the request's purpose code, length
64, then the raw Ed25519 signature over the request's message. It carries no key,
record or context for the client to adopt.

Unknown versions, kinds, roles or codes, nonzero reserved bytes, a length that does
not fill the packet exactly, or a second packet on the connection refuse.

## One request per connection

Each connection carries one request and at most one signature. There is no error
frame: every refusal shuts the connection down without saying which check failed, and
the client reports a refusal. There is no retry or reconnect inside the protocol; a
caller that tries again opens a new connection with a new request, and nothing of the
refused attempt carries over.

The listener's existing limits apply unchanged: at most four connections waiting for
their first packet, three seconds each; one connection handled at a time under the
15-second deadline; one native attempt per session, shared with endpoint proofs, so a
request that finds it occupied refuses without queuing. The native exchange has three
seconds, and the attempt never more than 30. The client has 20 seconds from opening
its admission to verifying the signature. No clock value crosses the wire.

## The client

Before connecting, the client decodes its own message under the team signing
contract: dispatch, exact length, re-encoding and self-binding against the device and
credential of its retained admission. It sends nothing it would refuse.

On the signature it requires the exact header, its purpose code and length 64, and
verifies the signature with `verify_strict` against the public key of its retained
admission over the bytes it sent. It checks the admission again after verifying. A
signature that verifies is possession evidence for that key; no earlier endpoint
proof on the connection is needed.

## The custodian

The custodian holds the session of one credential, whose admission record says which
table applies: a [version 2](LINUX-CREATION-ADMISSION.md#operational-record) record
the device table, a [version 3](#organization-root-key-in-linux-custody) record the
root table. A code from the other table refuses.

Before taking the native attempt slot it decodes the header and the message again
itself, dispatches by full domain, requires the exact length and re-encoding, and
binds the message's device and credential to its own retained admission. Then it
reserves and consumes the attempt, as for an endpoint proof.

It builds the native identity through a typed constructor that takes the sealed
message, never bytes:

- `SigningIdentity::for_team_device(blob, comment, &CurrentAdmission, DeviceTeamMessage)`
  requires a version 2 admission, the protected comment
  `vivac.device-key.v1:<device_id>:<credential_id>` equal to the record's, its public
  key, and a message bound to that device and credential.
- `SigningIdentity::for_organization_root(blob, comment, &CurrentAdmission, OrganizationAcceptance)`
  requires a version 3 admission, the protected comment
  `vivac.organization-root-key.v1:<credential_id>` and its public key.

The existing `SigningIdentity::new` stays the enrollment constructor and
`SigningIdentity::for_creation_binding` the creation one; neither accepts a team
message, and the new ones accept neither of theirs.

The native agent must list exactly one Ed25519 identity with that key and comment.
Signing runs under the session's gate with the endpoint proof's checkpoints: lock,
cancellation, lease invalidation, peer loss and deadline. The custodian verifies the
returned signature strictly against the admission's key over the message, checks the
admission, lease, peer and deadline again, and sends the signature with one
nonblocking send ordered against closure by the gate. A signature produced after an
invalidating event is discarded and never sent.

## Idle accounting

After the signature's send completes, the supervisor reports the request to the keeper
as served, as it does for an endpoint proof, and the idle limit runs from then
([closing and expiry](LINUX-CUSTODY-CLI.md#closing-and-expiry)). A refused request
or an unsent signature is not reported and does not move it. The seven-day maximum
from activation never moves.

## Organization root key in Linux custody

A root credential uses the same account store, opening permit, reservation, session
and locator as a device credential, keyed by its credential ID. What differs:

- **Protected comment:** exactly `vivac.organization-root-key.v1:<credential_id>`,
  57 bytes, inside the authenticated ciphertext like the device comment.
- **Package manifest version 2**, with the fields of
  [version 1](LINUX-OPENSSH-PROFILE.md#persistent-package-version-1) in order except
  `device_id`, replaced by `purpose`: `version` (2), `profile`, `purpose`
  (`organization-root`), `credential_id`, `public_key`, `key_sha256`, `key_size`.
  Version 1 stays the device manifest; each decoder refuses the other.
- **Admission record version 3**, with the fields of
  [version 2](LINUX-CREATION-ADMISSION.md#operational-record) in order except
  `device_id`, replaced by `purpose` (`organization-root`), and `version` 3. Bounds,
  canonical form and refusals are version 2's. A version 3 record is admission for a
  root credential only; version 2 stays the device record, without migration.
- **Creation binding:** the [same domain and layout](LINUX-CREATION-BINDING.md#fixed-signing-bytes),
  over the digest of the canonical version 3 record.
- **Endpoint proof:** the [same transcript](LINUX-ENDPOINT-PROOF.md#exact-signed-bytes);
  bytes 38–69 carry the digest of the version 3 record, and the native identity check
  uses the root comment.

`CurrentAdmission` opens a credential for an expected purpose. A reader expecting a
device credential refuses a version 3 record, and one expecting a root credential
refuses version 2. No device ID is invented for a root credential: an identifier that
names no device would only create a false binding.

Only the trusted bootstrap client creates a root credential, through the attended
producer with the [secret policy](LINUX-OPENSSH-SECRET-POLICY.md) and terminal rules
of device creation. `vivac device-key create-linux` keeps creating device keys only.
The `open-linux`, `close-linux`, `verify-linux-possession` and `retire-linux`
commands accept a root credential ID and keep their statuses and exit codes.

## Acceptance

Every case runs in a disposable virtual machine with an isolated provisioned account,
the Vivac binary, a keeper holding an active session and a client launched
independently with only the credential ID. Each signature is checked by a verifier
independent of Vivac.

| Case | Required observation |
|---|---|
| One valid request per device code, and code 16 on a root session | One signature, verified independently; the session's idle limit moves once. |
| One field changed in each message | The custodian refuses, or the signature fails verification for the original bytes. |
| Enrollment, creation-binding and endpoint-proof domains; `change.v1`, `change.v2`, `credential-revocation.v1` | Refused before native work. |
| Code 16 on a device session; codes 1 to 6 on a root session | Refused before native work. |
| A code that does not name the message's domain; a 222-byte session message sent under code 5 | Refused. |
| Each message one byte short or long; a header length that disagrees with the packet | Refused. |
| Device or credential of another credential in each self-bound message | Refused before native work. |
| An admission whose key or protected comment does not match the agent's identity | Refused without signing. |
| A second packet on the connection | Refused; no second native operation. |
| A request while an endpoint proof holds the native slot, and the reverse | The second refuses within its deadline without queuing. |
| Close, cancellation or terminal loss with a native signature in flight | No signature is sent; teardown and permit publication follow the keeper's rules. |
| Requester death before and after the native send | No signature is sent; the slot is released after the worker joins. |
| A forwarded descriptor or a sender that is not the connected peer | Refused. |
| A replaced locator, a residual socket, an expired session | The client refuses within its deadline; nothing prompts, retries or starts custody. |
| A refused request | The idle limit does not move. |
| Idle and maximum expiry with shortened limits around served requests | Expiry follows the last sent signature and never passes the maximum. |
| A root package presented with a version 1 manifest, a version 2 record or a device comment, and the reverse | Refused when opened. |

Tests distinguish a malformed frame, a kernel refusal, a signature refusal and
uncertain cleanup. This acceptance runs on the pilot's Ubuntu 26.04 after the custody
is accredited there; results from 24.04 do not count for it.

## Review

Accepted only after independent review and the maintainer's approval. After
acceptance, a change to any frame, code, limit, record or rule needs a new version.
