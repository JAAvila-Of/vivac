# Team transport profile, version 1

This profile fixes the bytes between a client and the organization's
coordinator: TLS settings, how the client pins the server, how a device
authenticates a session, and the frames that carry signed authority changes.
It is written for review before any implementation, as the
[shared-authority contract](TEAM-AUTHORITY.md#separate-authority-records) and
the [initial-trust contract](TEAM-BOOTSTRAP.md) require. Nothing here is
implemented yet.

It does not establish trust. A session can only authenticate a device that the
coordinator's admitted authority already binds. How the first administrator and
first devices become trusted, invitations, and recovery belong to other
contracts. Until those compose with this one, no deployable service is offered
([server platform contract](SERVER-PLATFORMS.md#process-and-service-boundary)).

## Scope

One coordinator process serves one organization's authority store. A client
opens one connection, authenticates one device credential, and may then submit
signed changes and receive notices that the authority revision advanced. The
profile carries no work events, no content and no content keys. Reading and
synchronizing the work tree need their own profile.

## TLS

- TLS 1.3 only. A client or server that negotiates anything else closes the
  connection.
- ALPN `vivac-team/1` is required on both sides. A connection without it is
  closed before any frame.
- The server presents a single self-signed X.509 certificate whose subject
  public key is Ed25519. Ed25519 is the only accepted handshake signature
  scheme. The server requests no client certificate.
- Cipher suites are the TLS 1.3 suites of the TLS library's default provider.
  No suite is added or removed by configuration.

The server's TLS key authenticates the endpoint only. It is separate from every
device and content key and signs nothing in the authority history.

## Server identity and pinning

The pin is the SHA-256 digest of the DER-encoded SubjectPublicKeyInfo of the
server certificate.

The client compares that digest with the pin it was given, in constant time,
and refuses the handshake on mismatch before sending any frame. The pin
replaces certificate-authority validation. The client does not consult the
operating system's trust store and does not check the host name or validity
dates. It still requires the handshake signature to verify under the pinned
key. Intermediate certificates are ignored and never used to validate anything.

For display and transfer, the pin is written in the same lowercase Crockford
alphabet as identifiers (`0123456789abcdefghjkmnpqrstvwxyz`). The 256 bits are
padded with four zero bits to 52 characters and grouped by four with hyphens.
That is 13 groups and 64 characters in total. The decoder accepts only this
canonical form.

A changed server key is a changed pin. Version 1 has no rotation: clients learn
a new pin the same way they learned the first one.

## Frames

After the TLS handshake every message is a frame:

| Field | Encoding |
|---|---|
| Type | One byte. |
| Reserved | One byte, zero. |
| Length | Unsigned 16-bit integer, big-endian: the payload length. |
| Payload | Exactly `Length` bytes, at most 16,384. |

A receiver refuses an unknown type, a nonzero reserved byte, a length above
the limit, a payload that does not decode to exactly its length, or a frame
that is not valid in the current state. Refusal closes the connection with
reason 1.

| Type | Name | Sender | Payload |
|---|---|---|---|
| 1 | Hello | client | Profile version, unsigned 16-bit big-endian, value 1. |
| 2 | Challenge | server | 32 random bytes. |
| 3 | Authenticate | client | Organization, device and credential identifiers, then a 64-byte Ed25519 signature. 142 bytes. |
| 4 | Session | server | Current revision (unsigned 64-bit big-endian) and checkpoint digest (32 bytes). |
| 5 | Submit | client | Request kind (one byte), request length (unsigned 16-bit big-endian), canonical request bytes, then the request's 64-byte signature. |
| 6 | Outcome | server | Result code (one byte), revision (unsigned 64-bit big-endian), checkpoint digest (32 bytes). |
| 7 | Query | client | Empty. |
| 8 | Advanced | server | Revision (unsigned 64-bit big-endian) and checkpoint digest (32 bytes). |
| 9 | Ping | either | 8 bytes chosen by the sender. |
| 10 | Pong | either | The 8 bytes of the Ping it answers. |
| 11 | Close | either | Reason code, one byte. |

Identifiers are the canonical 26-byte lowercase Crockford form used by the
[device-signature boundary](TEAM-IDENTITY-PROTOCOL.md#version-1-signed-bytes).
There are no separators or lengths between fixed-width fields.

The state machine is linear:

1. The client sends Hello. A version other than 1 is answered with Close
   reason 6.
2. The server sends Challenge.
3. The client sends Authenticate. On success the server sends Session. On
   failure it sends Close reason 2.
4. The session is open. The client may send Submit and Query; the server answers
   each in order with Outcome or Session, respectively. The server may send
   Advanced at any time. Either side may send Ping, and the other answers with
   Pong.

A client sends one Submit at a time and waits for its Outcome.

## Session authentication

The client signs these bytes with the device credential's Ed25519 key:

| Field | Encoding |
|---|---|
| Domain and version | ASCII `vivac.team.session.v1` followed by one zero byte, 22 bytes. |
| Organization | 26 bytes. |
| Device | 26 bytes. |
| Credential | 26 bytes. |
| Server pin | The 32-byte SHA-256 digest of the server's SubjectPublicKeyInfo. |
| Channel binding | 32 bytes from the TLS 1.3 exporter (RFC 8446, section 7.5), label `EXPORTER-vivac-session-v1`, no context. |
| Challenge | The 32 bytes from the Challenge frame. |

The message is 196 bytes. The signature uses `verify_strict`; batch,
prehashed and legacy interfaces are not used.

The server:

- refuses an organization other than the one it serves;
- looks up the verification key for the exact organization, device and
  credential in its admitted authority, never in the frame;
- refuses a revoked binding or an inactive principal;
- computes the pin and the exporter value itself;
- verifies the signature.

Every refusal sends the same Close reason 2, so the frame does not reveal which
check failed.

The exporter ties the signature to this TLS connection, so a signature relayed
through another connection fails. The challenge is fresh for every connection.

An open session proves possession of a bound device key at connection time. It
is not authority: it does not prove a person's presence, grants no permission,
and does not replace the signature each change carries.

## Change submission and outcomes

Submit carries one request in the exact canonical bytes of its own contract:

| Kind | Request | Contract |
|---|---|---|
| 2 | Signed authority change, version 2 | [Enrollment policy](TEAM-ENROLLMENT-POLICY.md) |
| 3 | Credential revocation, version 1 | [Credential revocation](TEAM-CREDENTIAL-REVOCATION.md) |

A server refuses a kind that its store's profile does not admit. The request's
device and credential must equal the session's. A session cannot submit
another device's request, even one validly signed. The store then decodes,
verifies and admits the request against current authority exactly as its own
contract states. The session adds no permission.

| Code | Result | Revision and digest |
|---|---|---|
| 0 | Admitted and durable | The new checkpoint. |
| 1 | Exact retry of an admitted operation | The checkpoint at which it was admitted. |
| 2 | Conflict with the expected revision | The current checkpoint. |
| 3 | Refused | The current checkpoint. |
| 4 | Unavailable, nothing admitted | The current checkpoint. |
| 5 | Commit outcome unknown | Zero revision, 32 zero bytes. |

After code 5 the server admits nothing for any session until it has reopened
its store from the retained checkpoint and reconciled. A client that receives
code 5, or loses the connection before an Outcome, sends Query on a new session
and compares checkpoints before resubmitting. An exact resubmission returns code
1 if the first attempt was admitted. Reusing an operation identifier with
different bytes is refused.

## Notices and liveness

After an admission becomes durable, the server sends Advanced to every other
open session of the organization. Advanced is a hint to read the current
authority, not authority itself: a client verifies what it reads before
accepting a revision, and never accepts a lower or conflicting one.

A connection with no frame for 300 seconds is probed with Ping. If no Pong
arrives within 30 seconds, it is closed with reason 5.

## Limits and timeouts

- From TCP accept to Session there are at most 10 seconds. Otherwise the
  connection closes with reason 3, or without a frame if TLS did not complete.
- The server has a configurable ceiling on open connections. A connection over
  the ceiling is closed after TLS with reason 3.
- The payload limit is 16,384 bytes. A request that does not fit needs a new
  profile version, not a larger frame.
- Admission is serialized by a single owner of the store. Its latency and
  memory are measured and recorded before any service is offered.

## Close reasons

| Code | Reason |
|---|---|
| 0 | Normal close |
| 1 | Protocol violation |
| 2 | Authentication refused |
| 3 | Limit or timeout exceeded |
| 4 | Server shutting down |
| 5 | Liveness timeout |
| 6 | Unsupported profile version |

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
- **Pin rotation, multiple organizations per server, work-tree synchronization
  and content encryption.**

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
| Device (text) | `01jx0000000000000000000dev` |
| Credential (text) | `01jx000000000000000000cred` |
| Exporter value (fixed for the vector) | `e0e1e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeef` |
| Challenge | `c0c1c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf` |

Session message, 196 bytes:

```
76697661632e7465616d2e73657373696f6e2e76310030316a78303030303030
3030303030303030303030303030726730316a78303030303030303030303030
3030303030303064657630316a78303030303030303030303030303030303030
63726564824c89aa8efb95ef93629b4519599129cace4adac9a6180daba31cee
d41ecee6e0e1e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaeb
ecedeeefc0c1c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacb
cccdcecf
```

Signature:

```
9534c5610707fd509a638355f7047c7a591493db33598be88dd186b5954810f8
5866a0874a70175be6ccd1bd8322d12ad85921f4e520fb3e295d5ab4e32b7f0f
```

The real exporter value depends on the TLS session. Implementations test the
fixed value above through the message builder and the exporter call
separately.

## Review

This profile is accepted only after an independent review of its bytes and
security properties and the maintainer's approval. Changing a field, a domain,
a label, a limit or a result code after acceptance requires a new profile
version.
