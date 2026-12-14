# Linux team signing over the local endpoint

This protocol lets a trusted client in the same Linux account ask an active custody
session for one signature over a team message, under the
[team signing contract](TEAM-SIGNING.md). It also places the organization root key
in the Linux account store. It reuses the
[endpoint locator and listener](LINUX-CUSTODY-IPC.md#candidate-independent-verifier-rendezvous)
and leaves the [endpoint proof](LINUX-ENDPOINT-PROOF.md) frames and the 112-byte
[control frame](LINUX-CUSTODY-IPC.md#fixed-control-frame) unchanged.

**What is implemented.** The frames, the selection by first packet, the custodian
and the client for the device table (codes 1 to 6), and the shared native
deadline, for team signatures and endpoint proofs alike. **What remains.** The
organization root key in the account store, with code 16 and the `linux-root-lab`
feature; until it exists every code 16 request refuses, since no session holds a
root credential. The team client's product signer calls this client when it
replaces the laboratory signer.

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
for a signature. Any other first packet closes the connection. The custodian
receives with a buffer larger than the longest request and refuses a longer packet,
data or control truncation, descriptors and unknown ancillary records, under the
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

Unknown versions, kinds, roles or codes, nonzero bytes 12 and 13, or a length that
does not fill the packet exactly refuse.

## One request per connection

Each connection carries one request and at most one signature. There is no error
frame: every refusal shuts the connection down without saying which check failed, and
the client reports a refusal. There is no retry or reconnect inside the protocol; a
caller that tries again opens a new connection with a new request, and nothing of the
refused attempt carries over.

A second packet from the client before the signature is sent ends the attempt: the
custodian discards any signature it holds, sends nothing and closes. It checks for
pending input under the gate immediately before the send. After the send it shuts the
connection down and closes it. A signing connection is never kept among the
completed endpoint-proof connections the listener retains for their verifiers, since
the client verifies against its admission and needs no live peer. While four such
endpoint-proof connections are retained, the listener closes every new connection of
either protocol, as it does today.

The listener's other limits apply unchanged: at most four connections waiting for
their first packet, three seconds each; one connection handled at a time under the
15-second deadline; one native attempt per session, shared with endpoint proofs, so a
request that finds it occupied refuses without queuing. The client has 20 seconds
from opening its admission to verifying the signature. No clock value crosses the
wire.

**One native deadline.** The whole native exchange, the identity list and then the
signature, shares a single three-second deadline that starts at the connection to
the agent; the identity-list connection and the rest of the exchange share that same
deadline. Every read and write uses what remains of it, and a reply that arrives in
pieces does not renew it. Waiting for the native worker uses the attempt's deadline,
which never exceeds 30 seconds. The same signer and deadline serve team
signatures and endpoint proofs alike; the native signature of the
[creation binding](LINUX-CREATION-BINDING.md) also shares one three-second
deadline with its own identity list.

**Inside a transport handshake.** The coordinator allows 10 seconds from TCP accept
to the Session frame ([limits](TEAM-TRANSPORT.md#limits-and-timeouts)). The client
cannot see the server's accept instant, so it measures from the start of its own
connection attempt and bounds its signing request by whichever ends first, those 10
seconds or its own 20. When the custody refuses, including a busy native slot, or
the time runs out, the client sends no Authenticate frame, closes the TLS connection
and reports the refusal. A later attempt is a new TLS connection with a new
challenge; the custody never holds a request waiting for the slot.

## The client

Before connecting, the client decodes its own message under the team signing
contract: dispatch, exact length, re-encoding and self-binding against the device and
credential of its retained admission. It sends nothing it would refuse.

On the reply it requires exactly 80 bytes, the header with kind 2, role 2, its own
purpose code and length 64, and verifies the signature with `verify_strict` against
the public key of its retained admission over the bytes it sent. Anything else is a
refusal. It checks the admission again after verifying. A signature that verifies is
possession evidence for that key; no earlier endpoint proof on the connection is
needed.

## The custodian

The custodian holds the session of one credential, whose admission record says which
table applies: a [version 2](LINUX-CREATION-ADMISSION.md#operational-record) record
the device table, a [version 3](#organization-root-key-in-linux-custody) record the
root table. A code from the other table refuses.

Before taking the native attempt slot it decodes the header and the message again
itself, dispatches by full domain, requires the exact length and re-encoding, and
binds the message's device and credential to its own retained admission. It does
not rely on the client having done so. Then it reserves and consumes the attempt, as
for an endpoint proof.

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

The native agent must list exactly one Ed25519 identity, with that key and comment;
zero identities, two, or one with another key or comment refuse without signing.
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

No device ID is invented for a root credential: an identifier that names no device
would only create a false binding.

**Expected purpose.** Opening an admission reads its record version and carries the
resulting purpose, device for version 2 and organization root for version 3, through
every later check: the comment the native identity must show, the record digest in
the creation binding and the endpoint transcript, and the signing table. Callers
differ only in what they accept:

| Caller | Accepts |
|---|---|
| `open-linux`, `close-linux`, `verify-linux-possession`, `retire-linux` | Either purpose; they receive only an ID, and their statuses and exit codes do not change. |
| The keeper, supervisor and verifier, through `CurrentAdmission::open_fixed_namespace` | Either purpose, carried from the record and never chosen by a request. |
| The team signing client | The purpose its message needs: device for codes 1 to 6, organization root for code 16. The other refuses before connecting. |
| The creation producer | The purpose it was asked to create; its own record and manifest versions must agree. |
| The Linux enrollment signing entry point, when it exists | Device only. |

In a product build only the trusted bootstrap client creates a root credential,
through the attended producer with the
[secret policy](LINUX-OPENSSH-SECRET-POLICY.md) and terminal rules of device
creation. `vivac device-key create-linux` keeps creating device keys only.

**Test-only creation.** Acceptance needs root credentials before the bootstrap
client exists. A cargo feature, `linux-root-lab`, adds a hidden command,
`vivac device-key lab-create-linux-root`, that runs the same attended producer for a
root credential. It turns on the `team` feature it lives in. The feature is off by
default, like the server's laboratory features: release archives do not contain
the command, and neither does a crates.io install unless the feature is requested
explicitly. A test checks that a build with `team` and without this feature
rejects the command as unknown. A binary built with the feature creates root
credentials indistinguishable from product ones; it is for tests only, and a root
key's trust never comes from how it was created but from the fingerprint the
organization publishes. The deny job already resolves every feature; the
implementation adds a Linux lint step with this feature so the laboratory code is
checked too. It uses the same isolated account rules as every Linux acceptance run.

## Acceptance

Every case runs in a disposable virtual machine with an isolated provisioned account,
the Vivac binary, a keeper holding an active session and a client launched
independently with only the credential ID. Each signature is checked by a verifier
independent of Vivac.

Two clients are used. The **product client** is the team signing client. The **raw
client** is a test tool that sends exact frames, bypasses every client check and
reports what came back, so the custodian's own refusals are observed apart from the
client's. Rows marked "raw" run with it; rows marked "both" run with each client and
require the product client to refuse before connecting.

| Case | Client | Required observation |
|---|---|---|
| One valid request per device code, and code 16 on a root session | product | One signature, verified independently; the session's idle limit moves once. |
| One self-bound device or credential field changed in each message | both | The custodian refuses before native work. |
| One byte changed in any other field so that it no longer decodes: domain, identifier alphabet or first character, action tag, a fixed or reserved value | raw | Refused before native work. |
| One byte changed in any other field to a value that still decodes canonically: a nonce, digest, commitment, revision or action payload | raw | A signature that verifies over the changed bytes and not over the original. |
| Enrollment, creation-binding and endpoint-proof domains; each domain of the refusal list | both | Refused before native work. |
| Code 16 on a device session; codes 1 to 6 on a root session | both | Refused before native work. |
| A code that does not name the message's domain; a 222-byte session message sent under code 5 | both | Refused. |
| Each message one byte short or long; a header length that disagrees with the packet | raw | Refused. |
| Unknown magic in the first packet | raw | Closed without a reply. |
| Unknown version, kind, role or code; nonzero bytes 12 and 13 | raw | Refused. |
| A packet longer than the longest request; truncated data; truncated control | raw | Refused. |
| A descriptor or an unknown ancillary record with the request | raw | Descriptors closed; refused. |
| No first packet within three seconds | raw | Closed without holding the native slot. |
| A second packet before the signature is sent | raw | No signature is sent; the connection closes. |
| A second packet after the signature | raw | The connection is already closed; no second native operation. |
| A reply with another code, a length other than 64, another kind or role, or a signature that does not verify | product, against a test custodian | The client reports a refusal. |
| The agent lists no identity, two matching identities, or one with another key or comment | raw | Refused without signing. |
| A request while an endpoint proof holds the native slot, and the reverse | both | The second refuses within its deadline without queuing. |
| Four retained endpoint-proof connections, then a signing request | raw | Closed; after one retained connection ends, a new request succeeds. |
| Close, cancellation or terminal loss with a native signature in flight | raw | No signature is sent; teardown and permit publication follow the keeper's rules. |
| Requester death before and after the native send | raw | No signature is sent; the slot is released after the worker joins. |
| A forwarded descriptor or a sender that is not the connected peer | raw | Refused. |
| A replaced locator, a residual socket, an expired session | product | The client refuses within its deadline; nothing prompts, retries or starts custody. |
| A refused request | raw | The idle limit does not move. |
| Idle and maximum expiry with shortened limits around served requests | product | Expiry follows the last sent signature and never passes the maximum. |
| A root package presented with a version 1 manifest, a version 2 record or a device comment, and the reverse | none: `open-linux` and the package and admission readers | Refused when opened. |
| The time runs out: a test team server, which applies no deadline of its own, sends its Challenge seven seconds after the client's connection start, and a test custodian holds its valid signature for five seconds | product, against both test peers | The client stops waiting when its 10 seconds end, sends no Authenticate frame and closes the TLS connection. |
| A fifth connection while four wait for their first packet ([listener limits](LINUX-CUSTODY-IPC.md#candidate-independent-verifier-rendezvous)) | raw | Closed without a reply; the four waiting are unaffected. |
| The native agent answers the identity list and stays silent on the sign request | raw | Closed three seconds after the connection to the agent; no signature is sent; the slot is released after the worker joins. |
| The native agent answers the identity list, then sends the sign reply one byte at a time, less than three seconds apart | raw | Closed three seconds after the connection to the agent; no signature is sent; the slot is released after the worker joins. |

A signing connection cannot reach the listener's 15-second connection deadline
after dispatch: decoding and reserving take no waiting, and the shared native
deadline ends three seconds after the connection to the agent. A peer that stalls
before its first packet is the three-second row above.

**What the machine can and cannot provoke.** The custody's agent is the
admitted system `ssh-agent`, checked by digest, and the custodian accepts only
that process as its peer, so no test agent can stand in for it inside a session.
Stopping the real agent stalls whichever native step comes next, which for a new
request is the identity list, under the same shared deadline. The rows for an
agent that answers the list and then stays silent, or sends its signature reply
one byte at a time, therefore run as unit tests of the signer against a test
agent, in the same machine; the rows with native work in flight stop the real
agent. The transport row's client end runs against a test custodian here; its
TLS half runs with the product signer, which is what signs inside the handshake.

Tests distinguish a malformed frame, a kernel refusal, a signature refusal and
uncertain cleanup. The Linux custody is accredited on Ubuntu 26.04 and 24.04
by the [OpenSSH profile](LINUX-OPENSSH-PROFILE.md). That accreditation does not
run this acceptance: the team-signing protocol's VM acceptance still runs on the
pilot's Ubuntu 26.04 together with its implementation, and results from 24.04
do not count for it.

## Review

Accepted only after independent review and the maintainer's approval. After
acceptance, a change to any frame, code, limit, record or rule needs a new version.
