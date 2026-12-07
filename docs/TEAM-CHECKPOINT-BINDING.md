# Checkpoint-bound requests

A signed authority request names the revision it was built on. Until now that was
the only predecessor it named. Within one honest history a revision number
identifies its predecessor, but a coordinator that shows different histories to
different clients can collect a signature made over one of them and admit it into
another history that merely reaches the same revision number. The
[shared-authority contract](TEAM-AUTHORITY.md#separate-authority-records) asks each
admitted transition to bind its predecessor; a revision number alone does not.

This profile adds the predecessor's checkpoint digest to the signed bytes, in new
versions of both request kinds, a new storage format that admits only them, and a
new version of the [transport](TEAM-TRANSPORT.md). `vivac-server`
implements it on Linux with fixture trust only: it serves transport version 2
over a format-6 store and nothing else, and the client library and the
laboratory client follow the stop rule below. It is not a deployable service.

## The bound digest

The checkpoint digest of a revision is the one the
[storage contract](TEAM-AUTHORITY-STORAGE.md) already defines: revision zero has
the bootstrap digest, and each admitted step's digest is SHA-256 over the previous
32-byte digest, the complete canonical request and its 64-byte signature. A
request now carries the digest of the revision it expects to extend, next to that
revision number.

A request is valid only on a history whose checkpoint at the expected revision has
exactly that digest. The same signature cannot be moved to another history, even
one with the same revision number and the same authority. Stores created from the
same trust share the bootstrap digest, so a request signed at revision zero is
valid in each of them: that is one shared prefix, not a transplant.

**What the signer actually knows.** Until the authority read profile exists, a
client learns the revision and digest it signs from the transport's notices, which
are [hints](TEAM-TRANSPORT.md#notices-and-liveness) it cannot verify. A coordinator
that lies can still show a client the history it chooses and obtain a fresh
signature on it. What binding buys is evidence: a signature names the exact
history its signer was shown, so it cannot count in any other, and any later reader
of the history can check it. It is not enforcement by the client today.

The signed revision and digest must come from one notice, never the revision of one
and the digest of another. A confirmation that grants privileged authority binds
the same digest as the request it confirms, so it cannot be reused on another
history either.

## Change requests, version three

The bytes are those of [version two](TEAM-ENROLLMENT-POLICY.md#version-two-signed-bytes)
with a new domain and the digest after the revision:

| Field | Encoding |
|---|---|
| Domain and version | ASCII `vivac.team.change.v3` followed by one zero byte, 21 bytes. |
| Organization, actor, device, credential, operation | 26 canonical ASCII bytes each. |
| Expected authority revision | Unsigned 64-bit integer, big-endian. |
| Expected checkpoint digest | 32 bytes. |
| Action | One tag byte and the version-two payload for that tag. |

Tags, payloads, masks and their refusals are exactly version two's. A request is
218 to 245 bytes; tags 6 and 7 give 219 bytes. The signature is a detached
64-byte Ed25519 signature verified strictly against the binding resolved from the
registry, never a key supplied by the request.

## Credential revocation, version two

The bytes are those of [version one](TEAM-CREDENTIAL-REVOCATION.md#canonical-request)
with a new domain and the digest after the revision:

| Field | Encoding |
|---|---|
| Domain | ASCII `vivac.team.credential-revocation.v2` followed by one zero byte, 36 bytes. |
| Organization, actor, signing device, signing credential, operation | 26 canonical ASCII bytes each. |
| Expected authority revision | Unsigned 64-bit integer, big-endian. |
| Expected checkpoint digest | 32 bytes. |
| Target device, target credential | 26 canonical ASCII bytes each. |

The request is exactly 258 bytes, with a separate 64-byte signature. Who may
revoke what is unchanged.

Both codecs refuse unknown domains, noncanonical identifiers, truncation and
trailing data, and re-encoding must reproduce the exact bytes. A version-two
change or version-one revocation cannot be read as the new version, and the old
decoders refuse the new domains.

## Admission

Admission checks, in this order:

1. The organization, an active principal, an unrevoked signing binding and the
   strict signature, exactly as the
   [revocation contract](TEAM-CREDENTIAL-REVOCATION.md#shared-ordering-and-retries)
   requires today. Nothing below runs for bytes whose signer is not currently
   valid.
2. An exact retry of an admitted operation returns its historical result. Exact
   means the complete request bytes, digest included. The same operation with any
   other bytes, or as the other request kind, is refused. A new operation when the
   history already holds its maximum number of operations is refused. Both happen
   before any revision check, as today.
3. An expected revision lower than the current one is a conflict when its digest
   equals the stored digest of that revision. With any other digest it is a fork
   refusal: the signer was shown another history, or the store was restored.
4. An expected revision higher than the current one is refused, and recorded as a
   fork refusal: a request ahead of the store is the clearest sign that the store
   was restored to an older state.
5. At the current revision, a digest different from the current one is a fork
   refusal.
6. The change is decided against current authority, as before.

A fork refusal is reported to the client as a refusal and recorded by the store
as its own reason, apart from policy refusals and conflicts. It is not a conflict
a client should rebuild and retry. The client can recognise only the fork at its
own revision (see transport version 2 below); a stale or future fork reaches it as
an ordinary refusal, so it stops without being able to say why, and the reason is
recorded only on the server.

The digest each check compares with is the verified one. In owner mode it is the
head the owner verified after its stored-head check, and the retained digest of
each earlier revision, never a value read from the database's metadata row. When
replaying, it is the digest the replay itself computed.

**Replay checks it too.** Opening or replaying a format-6 store refuses any entry
whose bound digest differs from the checkpoint before it, and so must any future
reader of a history with these requests. Without that, the binding would only be
as good as the coordinator that admitted the entry.

## Storage format 6

Format 6 has the same tables, limits and transaction rules as
[format 4](TEAM-AUTHORITY-STORAGE.md#registered-history-in-format-4), with
metadata version 6. Its entry DDL accepts change requests of 218 to 245 bytes or
revocation requests of exactly 258 bytes. The two ranges are disjoint from each
other, and the decoder dispatches on both bounds of each range to their strict
codecs, without retrying another codec after a refusal. They are not disjoint from
older formats' lengths (format 4's 226-byte revocation request falls inside the
change range): what keeps the versions apart is the new signing domains and each
format admitting only its own requests. Format 6 refuses formats 2 to 5 and they refuse it; there
is no migration, because only fixture stores exist.

Format 6 has no additional-device admission, which format 5 carries. Any store that
admits enrollment must adopt these request versions before it carries real
changes; format 5 stays a fixture profile bound by revision only.

Its bootstrap digest is SHA-256 over ASCII
`vivac.team.authority.registered-fixture.v2`, one zero byte, the 32-byte
version-one fixture bootstrap digest and the administrator's 26 canonical bytes,
so a format-6 history never shares a checkpoint with a format-4 one.

## Transport, version two

[Transport version 1](TEAM-TRANSPORT.md) is unchanged and stays as accepted.
Version 2 is identical except:

- ALPN is `vivac-team/2`. A client or server speaking one version refuses the
  other at the handshake.
- Submit kinds are 4, a version-three change request, and 5, a version-two
  credential revocation. Kinds 2 and 3 are not accepted in version 2 and are
  answered with Outcome code 3.
- A version-2 server serves a format-6 store and offers exactly one ALPN value.
- Result codes keep their numbers, with two changes in meaning. A request whose
  expected revision is higher than the current one gets code 3 rather than code
  2. Code 3 also covers fork refusals. When reconciling by resubmitting the same
  bytes, code 3 therefore means not admitted and refused, by policy or as a fork.
- The store owner has a fourth duty beside the three of version 1: it reports
  fork refusals apart from other refusals.
- **The client stops on a fork.** When an Outcome or notice reports, at the
  revision a request was signed for, a digest other than the one it signed, the
  client does not rebuild or re-sign. It tells the person that the server reported
  a different history for the same point and that the cause cannot be settled from
  this side. The digest itself is not shown as the explanation, because nobody can
  check it by eye.

Frames, sizes, the session message and its domain, the exporter label, close
codes, limits and timeouts are those of version 1. Keeping the session domain
across versions is safe: each exporter value belongs to one connection, it is
derived from that connection's handshake transcript (RFC 8446, sections 7.1 and
7.5), which includes the offered and selected ALPN, and each connection negotiates
exactly one version that both sides check.

## What this does not provide

It stops a coordinator from moving a signature between histories. It does not
stop a coordinator from showing two clients two different histories. Detecting
that needs clients to compare checkpoints with each other or with signed
checkpoints, which belongs to the authority read profile and to work-tree
synchronization. Within one connection a client already refuses two digests for
one revision.

## Test vectors

The expected digest below is an arbitrary value chosen for the vectors; the bytes
and signatures do not depend on how it was produced. An end-to-end check with a
real bootstrap and one admitted step belongs to the implementation's tests.

Identifiers and the device key are those of the
[transport vectors](TEAM-TRANSPORT.md#test-vectors), plus:

| Item | Value (text unless noted) |
|---|---|
| Operation | `01jx0000000000000000000p01` |
| Expected revision | 41 |
| Expected checkpoint digest (hex) | `a2ea73315640ad62f8ea937e7b369340f51aa7f27bddc36e0a7251cb743fe238` |
| Change target principal | `01jx000000000000000000prnc` |
| Revocation target device | `01jx00000000000000000dev02` |
| Revocation target credential | `01jx0000000000000000cred02` |

Change, version three, tag 6 (set own additional-device permission) with value
`1`, 219 bytes:

```
76697661632e7465616d2e6368616e67652e76330030316a7830303030303030
30303030303030303030303030726730316a7830303030303030303030303030
303030303070726e6330316a7830303030303030303030303030303030303030
64657630316a783030303030303030303030303030303030306372656430316a
78303030303030303030303030303030303030307030310000000000000029a2
ea73315640ad62f8ea937e7b369340f51aa7f27bddc36e0a7251cb743fe23806
30316a7830303030303030303030303030303030303070726e6301
```

Signature with the transport vectors' device seed:

```
b8034f776ddc575eeb2ea31240af983b244eeea3149c575c47e096fed0fcb24b
25ca75c1ea4b63880bd2ab9ee5e80b20030c91ab724e10dea54e99ae71867704
```

Credential revocation, version two, 258 bytes:

```
76697661632e7465616d2e63726564656e7469616c2d7265766f636174696f6e
2e76320030316a78303030303030303030303030303030303030303072673031
6a7830303030303030303030303030303030303070726e6330316a7830303030
30303030303030303030303030303064657630316a7830303030303030303030
30303030303030306372656430316a7830303030303030303030303030303030
3030307030310000000000000029a2ea73315640ad62f8ea937e7b369340f51a
a7f27bddc36e0a7251cb743fe23830316a783030303030303030303030303030
303030646576303230316a783030303030303030303030303030303063726564
3032
```

Signature:

```
6912a177eda68342ac16dffeeb104f44e7ead09aed238fc2b8da9f0f9a0debec
e834bfca437ace83df5c2bc2d72275a67e2afeadbff536d67af04d6ac3c8f302
```

## Review

This profile is accepted only after an independent review of its bytes and
reasoning and the maintainer's approval. After acceptance, changing a field, a
domain, a length or an admission rule requires a new version.
