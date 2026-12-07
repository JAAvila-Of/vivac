# Team transport profile, version 1

This profile fixes the bytes between a client and the organization's
coordinator: TLS settings, how the client pins the server, how a device
authenticates a session, and the frames that carry signed authority changes.
It is written for review before any implementation, as the
[shared-authority contract](TEAM-AUTHORITY.md#separate-authority-records) and
the [initial-trust contract](TEAM-BOOTSTRAP.md) require. `vivac-server`
implemented version 1 on Linux, with fixture trust only, and now serves
[version 2](TEAM-CHECKPOINT-BINDING.md#transport-version-two) instead. The
rules of version 1 stay as accepted.

It does not establish trust. A session can only authenticate a device that the
coordinator's admitted authority already binds. How the first administrator and
first devices become trusted, invitations, and recovery belong to other
contracts. Until those compose with this one, no deployable service is offered
([server platform contract](SERVER-PLATFORMS.md#process-and-service-boundary)).

## Scope

One coordinator process serves one organization's authority store, in the
registered-authority storage format (format 4 of the
[storage contract](TEAM-AUTHORITY-STORAGE.md)). A client opens one connection,
authenticates one device credential, and may then submit signed changes and
receive notices that the authority revision advanced. The profile carries no
work events, no content and no content keys. Reading authority records and
synchronizing the work tree need their own profiles.

## TLS

- TLS 1.3 only, with the `ring` cryptographic provider. Cipher suites are
  `TLS13_AES_128_GCM_SHA256`, `TLS13_AES_256_GCM_SHA384` and
  `TLS13_CHACHA20_POLY1305_SHA256`. Key exchange groups are X25519 and
  secp256r1.
- Every connection performs a full handshake. Session resumption is disabled
  on both sides: the server issues no tickets and keeps no session cache, and
  the client stores no sessions. Early data (0-RTT) is never sent or accepted.
  A resumed handshake would skip the pin check below.
- ALPN `vivac-team/1` names this profile and its version. Both sides check
  after the handshake that it was negotiated and close without a frame
  otherwise. A later profile version uses a new ALPN value.
- The server presents exactly one X.509 v3 certificate, self-signed, whose
  subject public key is Ed25519. Ed25519 is the only accepted handshake
  signature scheme. A chain of any other length is refused. The certificate's
  own signature is not checked: the pin, not the certificate, carries the
  trust. The server requests no client certificate.

The server's TLS key authenticates the endpoint only. It is separate from every
device and content key and signs nothing in the authority history.

## Server identity and pinning

The pin is the SHA-256 digest of the DER-encoded SubjectPublicKeyInfo of the
server certificate.

The client compares that digest with the pin it was given and refuses the
handshake on mismatch before sending any frame. The pin replaces
certificate-authority validation. The client does not consult the operating
system's trust store and does not check the host name or validity dates. It
still requires the handshake signature to verify under the pinned key.

For display and transfer, the pin is written in the same lowercase Crockford
alphabet as identifiers (`0123456789abcdefghjkmnpqrstvwxyz`). The 256 bits are
followed by four appended zero bits, giving 52 characters, grouped by four with
hyphens: 13 groups and 64 characters in total. The decoder accepts only this
canonical form. It refuses uppercase letters, other separators or group sizes,
and nonzero padding bits.

A changed server key is a changed pin. Version 1 has no rotation: clients learn
a new pin the same way they learned the first one. Because resumption is
disabled, a retired key cannot be used to continue an earlier session.

## Frames

After the TLS handshake every message is a frame:

| Field | Encoding |
|---|---|
| Type | One byte. |
| Reserved | One byte, zero. |
| Length | Unsigned 16-bit integer, big-endian: the payload length. |
| Payload | Exactly `Length` bytes, at most 16,384. |

| Type | Name | Sender | Payload | Bytes |
|---|---|---|---|---|
| 1 | Challenge | server | 32 random bytes. | 32 |
| 2 | Authenticate | client | Organization, principal, device and credential identifiers, then a 64-byte Ed25519 signature. | 168 |
| 3 | Session | server | Revision (unsigned 64-bit big-endian) and checkpoint digest (32 bytes). | 40 |
| 4 | Submit | client | Request kind (one byte), request length (unsigned 16-bit big-endian), canonical request bytes, then the request's 64-byte signature. | 67 + request |
| 5 | Outcome | server | Result code (one byte), revision, checkpoint digest. | 41 |
| 6 | Query | client | Empty. | 0 |
| 7 | Advanced | server | Revision and checkpoint digest. | 40 |
| 8 | Ping | server | 8 bytes chosen by the server. | 8 |
| 9 | Pong | client | The 8 bytes of the Ping it answers. | 8 |
| 10 | Close | either | Reason code, one byte. | 1 |

Identifiers are the canonical 26-byte lowercase Crockford form used by the
[device-signature boundary](TEAM-IDENTITY-PROTOCOL.md#version-1-signed-bytes).
There are no separators or lengths between fixed-width fields.

## States

1. After the handshake the server sends Challenge.
2. The client sends Authenticate. On success the server sends Session. On
   failure it sends Close reason 2.
3. The session is open. The client may send Submit and Query. The server
   answers each, in order, with Outcome or Session respectively. The client
   sends one Submit at a time and waits for its Outcome before sending another
   Submit. Query may be sent between Submits.
4. The server may send Advanced and Ping at any time while the session is
   open. The client answers each Ping with Pong.

A receiver closes the connection with reason 1 on any of these:

- an unknown type or nonzero reserved byte;
- a length above the limit, or different from the type's fixed size;
- a payload that does not decode to exactly its length;
- a frame sent by the wrong side;
- a client frame other than Authenticate before Session;
- a second Submit before its Outcome;
- a Pong that does not answer the outstanding Ping.

The revision a client receives on one connection never decreases across
Session, Advanced and Outcome codes 0, 2, 3 and 4, and one revision always
comes with the same digest on that connection. A client that receives a lower
revision, or the same revision with another digest, closes with reason 1. Code 1
reports a historical checkpoint and code 5 reports none, so neither takes part
in that order.

The server has no liveness duty toward the client. A client detects a dead
server by sending Query and closing with reason 5 if no Session answer arrives
within 30 seconds.

## Closing

The sender of Close follows it with a TLS `close_notify` and stops reading. The
receiver does not answer. A receiver treats an unknown reason as reason 1. A
connection that ends without Close and `close_notify` is a lost connection,
and any Submit without an Outcome is a lost response.

| Code | Reason |
|---|---|
| 0 | Normal close |
| 1 | Protocol violation |
| 2 | Authentication refused, or the session's authority ended |
| 3 | Limit or timeout exceeded |
| 4 | Server shutting down or store unavailable |
| 5 | Liveness timeout |

When shutting down, the server finishes the admission in progress and sends
its Outcome before Close reason 4.

## Session authentication

The client signs these bytes with the device credential's Ed25519 key:

| Field | Encoding |
|---|---|
| Domain and version | ASCII `vivac.team.session.v1` followed by one zero byte, 22 bytes. |
| Organization | 26 bytes. |
| Principal | 26 bytes. |
| Device | 26 bytes. |
| Credential | 26 bytes. |
| Server pin | The 32-byte SHA-256 digest of the server's SubjectPublicKeyInfo. |
| Channel binding | 32 bytes from the TLS 1.3 exporter (RFC 8446, section 7.5), label `EXPERIMENTAL-vivac-team-session-v1`, empty context. |
| Challenge | The 32 bytes from the Challenge frame. |

The message is 222 bytes. The signature is verified with `verify_strict`;
batch, prehashed and legacy interfaces are not used. The device key must
already be unlocked before the client connects, because unlocking can wait on
a person and the handshake has a deadline.

The server:

- refuses an organization other than the one it serves;
- looks up the binding for the exact four identifiers in its owner's verified,
  in-memory authority state, never in the frame and never by replaying the
  store for an unauthenticated peer;
- refuses a revoked binding or an inactive principal;
- computes the pin and the exporter value itself;
- verifies the signature. When the lookup fails, it verifies the same message
  against a fixed internal key, so both paths do one verification.

Every refusal sends the same Close reason 2. The frame does not reveal which
check failed.

The exporter value comes from a transcript that includes the server's
certificate, so it already binds the session to this server and this
connection. A signature relayed through another connection fails. The pin and
the fresh challenge are bound as well, as defence in depth.

An open session proves possession of a bound device key at connection time. It
is not authority: it does not prove a person's presence, grants no permission,
and does not replace the signature each change carries.

A session lasts only as long as its authority. After each durable admission,
before sending any Advanced, the store owner closes with reason 2 every session
whose binding or principal is no longer active
([revocation](TEAM-AUTHORITY.md#revocation-and-in-flight-delivery)).

## Change submission and outcomes

Submit carries one request in the exact canonical bytes of its own contract:

| Kind | Request | Contract |
|---|---|---|
| 2 | Signed authority change, version 2 | [Enrollment policy](TEAM-ENROLLMENT-POLICY.md) |
| 3 | Credential revocation, version 1 | [Credential revocation](TEAM-CREDENTIAL-REVOCATION.md) |

The request length field must equal the payload length minus 67; otherwise the
frame is malformed and the connection closes with reason 1. The request must
decode under the codec its kind names; the decoder never falls back to another
codec. The request's organization, principal, device and
credential must equal the session's. A session cannot submit another device's
request, even one validly signed. A request of an unknown kind, of a kind the
store's format does not admit, or with a mismatched identity is answered with
Outcome code 3; the session stays open. The store then decodes, verifies and
admits the request against current authority exactly as its own contract
states. The session adds no permission.

| Code | Result | Revision and digest |
|---|---|---|
| 0 | Admitted and durable | The new checkpoint. |
| 1 | Exact retry of an admitted operation | The checkpoint at which that operation was admitted. |
| 2 | Conflict: the expected revision is not current | The current checkpoint. |
| 3 | Refused | The current checkpoint. |
| 4 | Unavailable, nothing admitted | The current checkpoint. |
| 5 | Commit outcome unknown | Zero revision and 32 zero bytes. |

A result code outside this table, or code 5 with any nonzero revision or digest
byte, is a protocol violation: the client closes with reason 1.

This profile requires three properties of the store owner. It keeps every
admitted revision's checkpoint digest from its verified replay, for code 1. It
reports a revision conflict separately from other refusals, for code 2. It
answers session lookups from its verified in-memory state, as stated under
session authentication. None of them changes which requests are accepted or
refused.

After code 5 the server closes every session with reason 4. Until it has
reopened its store from the retained checkpoint and reconciled, it answers new
connections with Close reason 4 instead of Session.

**Reconciling a lost or uncertain result.** On a new session, the client sends
the exact same request again. The store checks for an exact retry before it
checks the revision, so the answer is decisive:

- code 1 means the first attempt was admitted;
- code 0 means it was not, and it is admitted now;
- code 2 means it was not admitted and is stale;
- code 3 means it was not admitted and current authority refuses it.

Checkpoints alone cannot answer this, because other sessions also advance the
revision. Reusing an operation identifier with different bytes is refused.

A credential that revokes itself and receives code 5 cannot open a session to
reconcile. That result stays uncertain for that credential by design. This
profile cannot settle it: another credential cannot resend those bytes, and a
different request under the same operation is refused. It is settled by reading
authority records under another credential, through the separate read profile,
or by a separately authorized audit or recovery flow.

## Notices and liveness

The revision and digest in Session, Outcome and Advanced are hints. A client
never updates its last accepted authority revision from them. Accepting a
revision requires reading and verifying authority records, which this profile
does not carry.

After an admission becomes durable, and after the session cleanup above, the
server sends Advanced to every other open session of the organization. It
sends nothing for code 1.

The server probes a session that has sent no frame for 300 seconds with Ping.
If no Pong arrives within 30 seconds, it closes with reason 5.

## Limits and timeouts

- From TCP accept to Session there are at most 10 seconds. Otherwise the
  connection closes with reason 3, or without a frame if TLS did not complete.
- The server has two configurable ceilings: connections that have not reached
  Session, which is also limited per source address, and open sessions. A
  connection over either ceiling is closed with reason 3, or without a frame if
  TLS did not complete.
- The payload limit is 16,384 bytes. A request that does not fit needs a new
  profile version, not a larger frame.
- Admission is serialized by a single owner of the store. Its latency and
  memory are measured and recorded before any service is offered.

## What this profile does not provide

- **First trust.** A server cannot authenticate a device its authority does not
  already bind. A pin learned from the server itself, a successful handshake or
  a login is never a trust root.
- **Protection from a malicious coordinator.** The coordinator orders
  transitions and is trusted for liveness, as the shared-authority contract
  states. A request currently binds its predecessor only by revision number. A
  coordinator able to present different histories to different clients is not
  detected by this profile. Binding requests to the checkpoint digest is
  required before real changes are admitted, in its own reviewed version.
- **Reading authority, pin rotation, multiple organizations per server,
  work-tree synchronization and content encryption.**

## Test vectors

All values are hexadecimal unless noted.

| Item | Value |
|---|---|
| Server Ed25519 seed | `202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f` |
| Server public key | `29acbae141bccaf0b22e1a94d34d0bc7361e526d0bfe12c89794bc9322966dd7` |
| SubjectPublicKeyInfo | `302a300506032b657003210029acbae141bccaf0b22e1a94d34d0bc7361e526d0bfe12c89794bc9322966dd7` |
| Pin | `824c89aa8efb95ef93629b4519599129cace4adac9a6180daba31ceed41ecee6` |
| Pin, displayed (text) | `g968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk0` |
| Device Ed25519 seed | `000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f` |
| Device public key | `03a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664125531b8` |
| Organization (text) | `01jx00000000000000000000rg` |
| Principal (text) | `01jx000000000000000000prnc` |
| Device (text) | `01jx0000000000000000000dev` |
| Credential (text) | `01jx000000000000000000cred` |
| Exporter value (fixed for the vector) | `e0e1e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeef` |
| Challenge | `c0c1c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf` |

Session message, 222 bytes:

```
76697661632e7465616d2e73657373696f6e2e76310030316a78303030303030
3030303030303030303030303030726730316a78303030303030303030303030
30303030303070726e6330316a78303030303030303030303030303030303030
3064657630316a7830303030303030303030303030303030303063726564824c
89aa8efb95ef93629b4519599129cace4adac9a6180daba31ceed41ecee6e0e1
e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeefc0c1
c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf
```

Signature:

```
d2a226c812771efe0e4c85ee86dfb83a642144738da35312d280e5d0660a2003
10292ae94904e2157a83d5961f99af8ef476cfe5a5e8a51898f43708604b1d01
```

Frames:

| Frame | Bytes |
|---|---|
| Challenge with the challenge above | `01000020` followed by the 32 challenge bytes |
| Query | `06000000` |
| Close, protocol violation | `0a00000101` |

Pin strings the decoder refuses (text):

| Input | Why |
|---|---|
| `G968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk0` | Uppercase letter. |
| `g968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk1` | Nonzero padding bits. |
| `g968kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk0` | Missing separator. |
| `g968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk` | Too short. |

The real exporter value depends on the TLS session. Implementations test the
message builder with the fixed value above, and the exporter call separately
against a recorded TLS 1.3 session.

## Review

This profile is accepted only after an independent review of its bytes and
security properties and the maintainer's approval. Changing a field, a domain,
a label, a limit or a result code after acceptance requires a new profile
version and a new ALPN value.
