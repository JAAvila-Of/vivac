# Bootstrap implementation profile, version 1

This profile fixes the bytes, channel and storage for the
[initial organization trust](TEAM-BOOTSTRAP.md) ceremony: the first administrator
of a new organization, with a passkey, accepted by the organization's own root key.
It is the "reviewed implementation profile" that contract asks for. Nothing here is
implemented yet; it is written for review first.

It reuses, unchanged, the reviewed encodings of the
[registration profile](PASSKEY-REGISTRATION.md) and the
[final confirmation](FINAL-PROPOSAL-PROBE.md), and moves them from the laboratory into
this ceremony. It adds the organization root key, the draft and final proposal bytes,
the two acceptance signatures, a bootstrap channel, storage format 7 and transport
version 3.

## Roles and keys

- **The founder** is the organization's designated authority and, in this profile,
  also its first principal. The two roles remain distinct acts with distinct
  signatures, as the contract allows.
- **The organization root key** is an Ed25519 key the founder's trusted client
  creates in native custody, separate from any device key. It signs only the
  organization-acceptance message below. It is the organization's trust anchor: its
  public key is bound in the proposal and travels with every later invitation, like
  the server's pin.
- **The first device key** is the founder's ordinary [device key](DEVICE-KEYS.md). It
  signs the candidate proof, the principal acceptance and the final possession
  message, each under its own domain.
- **The coordinator** verifies passkeys with Passki 0.5.0 on Graviola 0.4.5, which
  requires Linux x86_64 with the CPU features of the
  [assertion profile](DEVICE-ENROLLMENT-ASSERTIONS.md). A team server is therefore
  Linux x86_64 until another verifier passes the same audit.

A trusted client refuses to sign with the root key any message whose domain is not
`vivac.team.bootstrap.organization-acceptance.v1`, and refuses to sign that domain
with a device key. The separation is by key purpose as well as by domain.

## Independent expectations

The founder's trusted client builds the draft and the final proposal itself. Its
expectations come from the founder, never from the server: the organization and
operation identifiers it generates, the server's endpoint and pin as given by the
operator out of band, the grant plan the founder chooses, and the root and device
keys it creates. Values observed from the server (the registration result and the
ceremony challenges) enter the proposal only as evidence bound by their
commitments. The server never supplies a digest for the founder to compare.

## The bootstrap code

`vivac-server init` creates 16 random bytes, the **bootstrap code**, and shows it
only on the server's console, written in the identifier alphabet as 26 characters
grouped by four (the last group has two). The operator gives it to the founder out
of band, with the endpoint and pin. It is what stops an unauthenticated first
connection from being accepted because it is first.

The code is single use. It is consumed by the durable bootstrap commit. After five
failed unlocks the server discards it, and the operator must create a new one.
The code authenticates the channel; it grants no authority and is not part of the
proposal.

## Bootstrap channel

While its state has no authority store, the server offers only ALPN
`vivac-bootstrap/1` and refuses ordinary sessions. Once bootstrap commits it offers
only the team transport. TLS, pinning, frame header, size limit and close codes are
those of [transport version 1](TEAM-TRANSPORT.md); the frames differ:

| Type | Name | Sender | Payload |
|---|---|---|---|
| 1 | Challenge | server | 32 random bytes. |
| 2 | Unlock | client | HMAC-SHA256 below, 32 bytes. |
| 3 | Draft | client | Draft bytes (u16 length), then the candidate proof (u16 length). |
| 4 | Register | server | The WebAuthn registration options' 32-byte challenge. |
| 5 | Registered | client | The registration response JSON exactly as the browser returned it (u16 length). |
| 6 | Registration | server | Registration outcome: code byte; when verified, the registration record commitment (32 bytes) and the registration fields of the final proposal, in its encoding (credential identifier through attestation format). |
| 7 | Propose | client | Final proposal bytes (u16 length), organization-acceptance signature (64), principal-acceptance signature (64), final possession signature (64). |
| 8 | Assert | server | The final assertion challenge (32 bytes), echoed for the client's comparison. |
| 9 | Asserted | client | The assertion response JSON exactly as the browser returned it (u16 length). |
| 10 | Admitted | server | Outcome code byte, revision 0 and the 32-byte initial checkpoint digest. |
| 11 | Close | either | Reason byte, as in transport version 1. |

The unlock MAC is HMAC-SHA256 keyed with the 16 code bytes over ASCII
`vivac.team.bootstrap.unlock.v1`, one zero byte, the server pin (32 bytes), the
32-byte TLS exporter value with label `EXPERIMENTAL-vivac-team-bootstrap-v1` and empty
context, and the challenge. A wrong MAC closes with reason 2 and counts toward the
five failures. Frames arrive in the order of the table; anything else closes with
reason 1. One ceremony per connection; a lost connection abandons it.

Registration outcome codes: 0 verified, 3 refused. Admission outcome codes: 0
admitted, 1 exact retry of the committed bootstrap, 3 refused, 4 unavailable, 5
commit outcome unknown, with the reconciliation rules of transport version 1.

## Draft and final proposal

Both are a single byte string, fields in this order, with no separators:

| Field | Encoding |
|---|---|
| Domain | ASCII `vivac.team.bootstrap.draft.v1` or `vivac.team.bootstrap.proposal.v1`, then one zero byte. |
| Organization | 26 canonical identifier bytes, new. |
| Operation | 26 canonical identifier bytes, the bootstrap operation. |
| Profile version | Unsigned 16-bit big-endian, 1. |
| Coordinator pin | 32 bytes. |
| Coordinator endpoint | One length byte, then ASCII `host:port`, at most 255 bytes. |
| Transport | One length byte, then the ALPN the store will serve: `vivac-team/3`. |
| Organization root key | 32-byte Ed25519 public key. |
| First principal, device, credential | 26 canonical identifier bytes each. |
| Device key | 32-byte Ed25519 public key. |
| Passkey user handle | One length byte, then 1 to 64 opaque random bytes. |
| RP identifier | Unsigned 16-bit length, then ASCII `localhost`. |
| Origin | Unsigned 16-bit length, then ASCII `http://localhost:<port>`. |
| User verification | One byte, 1 (required). |
| Capabilities | One byte: bits 0 to 3 are manage members, manage projects, grant project access, manage organization capabilities. Other bits zero. |
| Enrollment-policy administrator | One byte, 0 or 1. |
| Own additional device | One byte, 0 or 1. |
| Project grants | One byte, 0. Bootstrap grants no project permission. |
| Delegation rule | One byte, 0: the existing model's rule for each capability. Any other value refuses. |
| Recovery authority | One byte, 0: none established. |
| Content-key custody | One byte, 0: none established. |
| Ceremony nonce | 32 random bytes. |
| Issuance and expiry | Unsigned 64-bit big-endian Unix seconds each. Expiry is at most 900 seconds after issuance. |

The draft ends there. The final proposal continues with:

| Field | Encoding |
|---|---|
| Draft commitment | 32 bytes, SHA-256 of the draft bytes. |
| Credential identifier | Unsigned 16-bit length, then 1 to 1023 bytes. |
| COSE public key | Unsigned 16-bit length, then the exact bytes registered, at most 256. |
| Algorithm | Signed 32-bit big-endian: -8 (EdDSA) or -7 (ES256). |
| Signature counter | Unsigned 32-bit big-endian, as registered. |
| Backup eligible, backup state | One byte each, 0 or 1, as registered. |
| AAGUID | 16 bytes, as registered. |
| Attestation format | One length byte, then ASCII `none`. |
| Registration record commitment | 32 bytes, the registration profile's commitment. |

The **proposal commitment** is SHA-256 of the complete final proposal bytes.
Decoders refuse truncation, trailing bytes, out-of-range lengths and values,
non-canonical identifiers, a draft whose fields differ from the proposal's and an
expiry already passed. Re-encoding reproduces the exact bytes.

All registration fields are the registration verifier's output for the exact draft,
as returned in Registration (frame 6). The client recomputes the record commitment
itself from the registration challenge it received and the response it relayed, and
refuses unless it equals the one in frame 6. It accepts the fields from no other
source. Because the verifier runs on the coordinator, the client cannot check the
fields against the response by itself; replay re-derives them from the retained
response and refuses a store where they differ.

## Registration and final assertion

Registration follows the [registration profile](PASSKEY-REGISTRATION.md) with its
challenge, request policy and record commitment unchanged, with these inputs:

- the candidate is the device key's possession proof over the draft commitment,
  produced by `vivac device-key prove` for the bootstrap purpose;
- the reviewed proposal commitment is the draft commitment;
- the RP identifier is `localhost` and the origin `http://localhost:<port>`. This is
  the one exception to that profile's HTTPS origin: a browser treats
  `http://localhost` as a secure context, and the page is served by the trusted
  client itself on loopback for the duration of the ceremony, never by the
  coordinator.

The final assertion and the final possession signature follow the
[final confirmation](FINAL-PROPOSAL-PROBE.md#experimental-challenge-and-signing-message)
unchanged, with the proposal commitment as the opaque proposal input. The final
possession signature is the device key's signature over
`vivac.device.final-confirmation.v1`, one zero byte and that challenge.

**RP identifier risk.** Every local page can ask the browser for an assertion of a
`localhost` credential, and all organizations share that RP identifier. The
challenge binds this organization, operation and proposal; the request allows only
the exact registered credential; user verification is required each time. A local
program able to drive the browser is already inside the device's trust boundary.

## Acceptances

The **organization acceptance** is the root key's Ed25519 signature over ASCII
`vivac.team.bootstrap.organization-acceptance.v1`, one zero byte, the organization,
the operation and the proposal commitment.

The **principal acceptance** is the device key's Ed25519 signature over ASCII
`vivac.team.bootstrap.principal-acceptance.v1`, one zero byte, the organization, the
operation, the principal, the device, the credential and the proposal commitment.

The trusted client produces each only after showing the person the complete grant
plan, the server endpoint and pin, the RP identifier and origin, and the expiry, and
after the person confirms in the terminal. Confirming once produces neither
signature for another proposal. A passkey verification or a possession signature
alone is not acceptance.

## Admission

The server, holding the ceremony state privately with its original deadline,
checks before committing, refusing at the first failure: the unlock; the draft and
candidate proof; the registration under the registration profile; that the
proposal's draft fields equal the draft's and its registration fields equal the
verified result; the organization acceptance under the root key in the proposal;
the principal acceptance and final possession under the device key in the proposal;
the final assertion with fresh UP and UV under the exact registered credential; that
the expiry has not passed; and that no authority store exists yet.

It then creates the store in one durable transition containing the organization,
the first principal and its signing binding, the passkey association with its
verified successor counter and backup state, the explicit grants, the consumed code
and the complete evidence. Acknowledgement follows the commit. A retry after a lost
acknowledgement sends the same Propose and Asserted frames and receives code 1 with
the same checkpoint, without a second assertion being consumed.

## Storage format 7

Format 7 is [format 6](TEAM-CHECKPOINT-BINDING.md#storage-format-6) with metadata
version 7, plus a one-row `bootstrap` table holding the final proposal, the three
signatures, the registration response and the assertion response, and a `passkeys`
table holding, per principal, the credential identifier, COSE key, algorithm,
counter and backup flags. Formats 2 to 6 and format 7 refuse each other.

Its revision-0 checkpoint digest is SHA-256 over ASCII
`vivac.team.authority.bootstrap.v1`, one zero byte, the proposal commitment and the
SHA-256 of the three signatures and the two responses, each response preceded by its
unsigned 16-bit length. It is not derived from any fixture domain.

Opening a format-7 store replays the bootstrap record completely: both acceptances,
the final possession, the registration and the final assertion, against the
proposal's own keys. A store whose bootstrap record does not verify refuses to open.
Replay therefore also requires the Linux x86_64 verifier.

## Transport version 3

[Transport version 2](TEAM-CHECKPOINT-BINDING.md#transport-version-two) with ALPN
`vivac-team/3`, served over a format-7 store. Everything else is unchanged. A client
learns the organization root key, pin and endpoint from its own bootstrap or from an
invitation, and keeps the initial checkpoint as its first accepted revision.

## What this profile does not provide

It establishes no recovery custodian and no content key; those need their own acts
signed by the root key. It does not protect against a coordinator that verifies
passkeys falsely at the moment of the ceremony: the retained evidence lets any later
reader re-verify it. It does not define invitations or the admission of other
members, which come next.

## Test vectors

Identifiers, device key and pin are those of the [transport vectors](TEAM-TRANSPORT.md#test-vectors),
plus these (text unless noted):

| Item | Value |
|---|---|
| Operation | `01jx000000000000000000b0t1` |
| Organization root key seed (hex) | `404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f` |
| Organization root public key (hex) | `2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d` |
| Endpoint | `10.16.100.16:7443` |
| User handle (hex) | `a0a1a2a3a4a5a6a7a8a9aaabacadaeaf` |
| Origin | `http://localhost:47100` |
| Grants | capabilities `0x0f`, enrollment administrator 1, own additional device 1 |
| Nonce (hex) | 32 bytes of `5a` |
| Issuance, expiry | 1797000000, 1797000900 |
| Credential identifier (hex) | `101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f` |
| COSE key (hex) | `a401010327200621582029acbae141bccaf0b22e1a94d34d0bc7361e526d0bfe12c89794bc9322966dd7` |
| Algorithm, counter, backup flags, AAGUID | -8, 0, 0 and 0, sixteen zero bytes |
| Registration record commitment (hex) | SHA-256 of ASCII `registration record vector` |
| Bootstrap code (hex) | `c0c1c2c3c4c5c6c7c8c9cacbcccdcecf`, displayed `r30w-5gy4-rq3c-fj69-sb5w-skee-sw` |
| Exporter value, challenge (hex) | the transport vectors' exporter value; 32 bytes of `33` |

Draft commitment (397-byte draft):
`26ae8d0545ade535ad4a4ef123a0fe41673cf1cf031071745bba9a82ecaf3cce`

Final proposal, 573 bytes:

```
76697661632e7465616d2e626f6f7473747261702e70726f706f73616c2e7631
0030316a783030303030303030303030303030303030303030726730316a7830
3030303030303030303030303030303030623074310001824c89aa8efb95ef93
629b4519599129cace4adac9a6180daba31ceed41ecee61131302e31362e3130
302e31363a373434330c76697661632d7465616d2f332543b92ff1095511476a
dc8369db6ddc933665a11978dda1404ee1066ca9559d30316a78303030303030
30303030303030303030303070726e6330316a78303030303030303030303030
3030303030303064657630316a78303030303030303030303030303030303030
6372656403a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664
125531b810a0a1a2a3a4a5a6a7a8a9aaabacadaeaf00096c6f63616c686f7374
0016687474703a2f2f6c6f63616c686f73743a3437313030010f010100000000
5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a
000000006b1c0b40000000006b1c0ec426ae8d0545ade535ad4a4ef123a0fe41
673cf1cf031071745bba9a82ecaf3cce0020101112131415161718191a1b1c1d
1e1f202122232425262728292a2b2c2d2e2f002aa401010327200621582029ac
bae141bccaf0b22e1a94d34d0bc7361e526d0bfe12c89794bc9322966dd7ffff
fff800000000000000000000000000000000000000000000046e6f6e658cc8d8
dcd30aa17d1b77a257af6916f02a37ae2c6570f8dd02e98a25e9bf51f4
```

Proposal commitment: `2a0a8d01102a77092c0f8e0af9620e70d9f3a3c711be4ae34dace4006e3c86fc`

Organization acceptance signature (root key):
`6cdaddfca4af26e130385338821728fae404a3b424d13b7610dda05f82c4003cd2716a93c9216209b6db5427aba03d67c04fe392969c3384bcd9724ba480ce06`

Principal acceptance signature (device key):
`854d174437bdcb0edc9b968185e7569e6ff747ce83332ddb400d2a6bfff086c1a5e0503b332244cabecd12fb9e6a141bc1bc1b421a03355317897c7b574d3d06`

Unlock MAC: `77ca0f8994a6973057c7e93cb74cd6ba1d33f940ea1914973a7dcf5341e8adcf`

Registration, final assertion and final possession vectors are those of their own
profiles; a recorded end-to-end ceremony belongs to the implementation's tests.

## Review

This profile is accepted only after independent review and the maintainer's
approval. The person-facing display it requires is judged by a person before it is
built. After acceptance, a change to any field, domain, label, limit or rule needs a
new version.
