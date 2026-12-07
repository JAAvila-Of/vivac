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
new version of the [transport](TEAM-TRANSPORT.md). Nothing here is implemented
yet. It is written for review before implementation, like the contracts it
extends.

## The bound digest

The checkpoint digest of a revision is the one the
[storage contract](TEAM-AUTHORITY-STORAGE.md) already defines: revision zero has
the bootstrap digest, and each admitted step's digest is SHA-256 over the previous
32-byte digest, the complete canonical request and its 64-byte signature. A
request now carries the digest of the revision it expects to extend, next to that
revision number.

A request is valid only on a history whose checkpoint at the expected revision has
exactly that digest. The same signature cannot be moved to another history, even
one with the same revision number and the same authority.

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

1. An exact retry of an admitted operation returns its historical result, as
   today.
2. An expected revision lower than the current one is a conflict, whatever the
   digest.
3. An expected revision higher than the current one is refused.
4. At the current revision, an expected digest different from the current
   checkpoint digest is refused. It means the signer was shown another history,
   so it is reported as its own refusal reason in the store's diagnostics, not as
   a conflict a client should rebuild and retry.
5. The request is then verified and decided against current authority exactly
   as before.

## Storage format 6

Format 6 has the same tables, limits and transaction rules as
[format 4](TEAM-AUTHORITY-STORAGE.md#registered-history-in-format-4), with
metadata version 6. Its entry DDL accepts change requests of 218 to 245 bytes or
revocation requests of exactly 258 bytes. The two ranges are disjoint, and the
decoder dispatches by length to their strict codecs without retrying another
codec after a refusal. Format 6 refuses formats 2 to 5 and they refuse it; there
is no migration, because only fixture stores exist.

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
- A version-2 server serves a format-6 store.

Frames, sizes, the session message and its domain, the exporter label, result
and close codes, limits and timeouts are those of version 1. The session
signature does not repeat the version: the exporter value already depends on the
negotiated ALPN, because it is part of the handshake transcript.

## What this does not provide

It stops a coordinator from moving a signature between histories. It does not
stop a coordinator from showing two clients two different histories. Detecting
that needs clients to compare checkpoints with each other or with signed
checkpoints, which belongs to the authority read profile and to work-tree
synchronization. Within one connection a client already refuses two digests for
one revision.

## Test vectors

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
