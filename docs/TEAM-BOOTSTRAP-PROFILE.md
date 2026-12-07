# Bootstrap implementation profile, version 1

This profile fixes the bytes, channel and storage for the
[initial organization trust](TEAM-BOOTSTRAP.md) ceremony: the first administrator of a
new organization, with a passkey, accepted by the organization's own root key. It is
the "reviewed implementation profile" that contract asks for. Nothing here is
implemented yet; it is written for review first.

It supports one arrangement only: the founder is both the organization's designated
authority and its first principal, which the contract allows when the organization
authorizes it.

## Who trusts what

- **The organization root key** is an Ed25519 key that the founder's trusted client
  creates in native custody, separate from any device key. It signs only the
  organization-acceptance message below, and, where a platform's custody proves
  possession of every key it holds, that custody's own possession proofs (on Linux,
  the creation binding and the endpoint proof), whose domains cannot be read as a team
  message. A trusted client refuses any other domain with it, and refuses the
  organization-acceptance domain with a device key. This separation is correctness
  inside the trusted client, not a barrier against another process of the same user.
- **Its trust comes from the organization, not from Vivac.** The founder publishes the
  root key's fingerprint through a channel the organization controls (an internal
  document, the team's chat), and every member compares it in full when joining.
  An invitation carries the fingerprint, but an invitation alone is not enough.
  The **root fingerprint** is SHA-256 over ASCII `vivac.team.organization-root.v1`,
  one zero byte and the 32-byte public key, written like the server pin: 64
  characters in groups of four. A shortened form is never compared. Vivac
  cannot prevent an operator from acting as founder; the organization's channel is
  what does.
- **The first device key** is the founder's ordinary [device key](DEVICE-KEYS.md). It
  signs the candidate proof, the principal acceptance and the final possession, each
  under its own domain.
- **The coordinator** runs the reviewed WebAuthn verifier (Passki 0.5.0 on Graviola
  0.4.5), which needs Linux x86_64 with the CPU features of the
  [assertion profile](DEVICE-ENROLLMENT-ASSERTIONS.md). The trusted client does not
  rely on that verifier for what it can check itself: it derives every registration
  field from the response it relayed, so a coordinator cannot substitute the passkey's
  key.
- **Root key custody.** The root key lives in the founder's native custody like a
  device key. Backing it up and replacing it on loss are the organization's
  responsibility and need their own reviewed procedure; until then, losing it means no
  further root acts.

The founder's client builds the draft and the proposal from the founder's own
expectations: the identifiers it generates, the endpoint and pin the operator gave
out of band, the grant plan the founder chooses and the keys it creates. Values from
the coordinator enter only as bound evidence. No digest supplied by the coordinator
is ever the founder's expectation.

## The bootstrap code

`vivac-server init` creates 16 random bytes, the **bootstrap code**, and keeps it in
the state directory with owner-only access. It shows it only on the server's console,
in the identifier alphabet, 26 characters grouped by four (the last group has two),
most significant bits first with two zero bits appended. The operator gives it to the
founder out of band with the endpoint and pin. It authenticates the bootstrap channel
and grants nothing.

The code survives a restart. It is consumed by the durable bootstrap commit; the
store records that a code was consumed, never the code. Wrong unlocks are
delayed, one per second per source address, never counted towards discarding it,
so nobody can burn it by guessing. There is no global limit: a 128-bit code needs
none, and one would let a stranger lock the founder out. Only one ceremony can
be unlocked at a time; a second unlock while one is live is refused.

## Bootstrap channel

While its state has no authority store, the server offers only ALPN
`vivac-bootstrap/1` and refuses every other connection. After the bootstrap commits it
offers only `vivac-team/3`. TLS, pinning, frame header and close codes are those of
[transport version 1](TEAM-TRANSPORT.md). The frames:

| Type | Name | Sender | Payload |
|---|---|---|---|
| 1 | Challenge | server | 32 random bytes. |
| 2 | Unlock | client | The unlock MAC, 32 bytes. |
| 3 | Draft | client | Draft bytes with a 16-bit length, then the 64-byte candidate signature. |
| 4 | Register | server | Registration context: 32-byte nonce, issuance as unsigned 64-bit seconds. |
| 5 | Registered | client | The browser's registration response JSON, 16-bit length, at most 15,000 bytes. |
| 6 | Registration | server | Code byte (0 verified, 3 refused, 4 unavailable). When 0: the registration record commitment (32 bytes) and the final context, a 32-byte nonce and issuance (unsigned 64-bit). |
| 7 | Propose | client | Proposal bytes with a 16-bit length, then the organization acceptance, the principal acceptance and the final possession, 64 bytes each. |
| 8 | Assert | server | The final assertion challenge, 32 bytes. |
| 9 | Asserted | client | The browser's assertion response JSON, 16-bit length, at most 15,000 bytes. |
| 10 | Admitted | server | Code byte, revision as unsigned 64-bit, 32-byte checkpoint digest. |
| 11 | Close | either | Reason byte, as in transport version 1. |

Inner lengths must fill each payload exactly; anything else, and any frame out of this
order, closes with reason 1. The unlock MAC is HMAC-SHA256 keyed with the 16 code bytes
over ASCII `vivac.team.bootstrap.unlock.v1`, one zero byte, the server pin, the 32-byte
TLS exporter value (label `EXPERIMENTAL-vivac-team-bootstrap-v1`, empty context) and
the challenge. A wrong MAC closes with reason 2.

From TCP accept to a valid Unlock there are at most 10 seconds, with transport version
1's pre-session connection ceilings. After Unlock each side waits at most 300 seconds
for the next frame, and the whole ceremony ends at the draft's expiry. The server
refuses a draft whose expiry is past or more than 1,020 seconds after its own clock
(900 seconds plus the 120 seconds of tolerated skew). A lost connection abandons the ceremony and its private state; the
code stays unconsumed. Server clocks govern the deadlines; the client refuses issuance
times more than 120 seconds away from its own clock.

Admitted codes: 0 admitted, 3 refused, 4 unavailable, 5 commit outcome unknown, with
revision 0 and the checkpoint digest when 0, and zero revision and zero bytes
otherwise.

**After a lost Admitted.** The client connects again. If the server still offers
`vivac-bootstrap/1`, nothing was committed and the ceremony can start again with the
same code. If it offers `vivac-team/3`, the client opens an ordinary session with its
device key, reads the revision-0 checkpoint and compares it with the one it computed
itself; a Session at revision 0 whose digest equals the one it computed means admitted;
anything else is a refusal it reports to the person. A registration answered with
code 3 or 4 ends the ceremony; a new one needs a new draft. A passkey created in an
abandoned ceremony stays in the authenticator, unused; the client tells the person
it can be deleted there.

## Draft

A single byte string, fields in order, no separators:

| Field | Encoding |
|---|---|
| Domain | ASCII `vivac.team.bootstrap.draft.v1`, one zero byte. |
| Organization | 26 canonical identifier bytes, new. |
| Operation | 26 canonical identifier bytes. |
| Profile version | Unsigned 16-bit big-endian, 1. |
| Coordinator pin | 32 bytes. |
| Coordinator endpoint | One length byte, then `host:port`: a lowercase DNS name, a dotted IPv4 address or a bracketed IPv6 address, and a port from 1 to 65535 without leading zeros. |
| Transport | One length byte, then `vivac-team/3`. |
| Organization root key | 32-byte Ed25519 public key, different from the device key. |
| First principal, device, credential | 26 canonical identifier bytes each. |
| Device key | 32-byte Ed25519 public key. |
| RP identifier | One length byte, then `localhost` or a lowercase DNS name. |
| Origin | One length byte, then `http://localhost:<port>` with a port from 1 to 65535 other than 80 and without leading zeros, or `https://<RP identifier>` with an optional such port other than 443. |
| User verification | One byte, 1 (required). |
| Capabilities | One byte, bits 0 to 3: manage members, manage projects, grant project access, manage organization capabilities. Other bits zero. |
| Delegation | One byte, 0: the authority model's rules, shown to the person as written below. Any other value refuses. |
| Enrollment-policy administrator | One byte, 0 or 1. |
| Own additional device | One byte, 0 or 1. |
| Project permissions | One byte, 0: none granted. |
| Governance permissions | One byte, 0: none granted. |
| Recovery authority | One byte, 0: none established. |
| Content-key custody | One byte, 0: none established. |
| Client nonce | 32 random bytes. |
| Expiry | Unsigned 64-bit seconds, at most 900 seconds after the client's clock when building the draft. |

The passkey's WebAuthn user handle is the first principal's 26 identifier bytes.

**What the grants allow, shown as such.** Under the authority model, a holder of
manage-organization-capabilities can set organization capabilities for any active
principal, itself included, limited to capabilities it holds itself, with no limit on
how far that is passed on; together with enrollment-policy administration it can also
name other enrollment-policy administrators. A holder of grant-project-access can grant
project permissions to any principal, itself included, so "project permissions: none"
at bootstrap does not stop the founder from granting itself content access later.
An enrollment-policy administrator, even without other capabilities, can grant
own-additional-device eligibility to any active principal, itself included. A holder
of manage-members can revoke any principal, other administrators included.
Manage-members and manage-projects grant no content access by themselves. The trusted
client shows these consequences, not just the capability names.

The coordinator builds the authority with a constructor that takes this exact plan and
adds nothing; the existing signed fixture bootstrap, which hard-codes all four
capabilities and enrollment-policy administration, is not used. Admission checks that
the resulting grants equal the plan, every empty set included.

The **candidate signature** is the device key's signature over ASCII
`vivac.team.bootstrap.candidate.v1`, one zero byte and the SHA-256 of the draft (the
**draft commitment**). It is this ceremony's own purpose; the enrollment proof cannot
stand in for it.

## Registration

The **registration challenge** is SHA-256 over ASCII
`vivac.team.bootstrap.registration.v1`, one zero byte, the draft commitment, the
candidate signature, and the registration context's nonce and issuance. The request
offers EdDSA (-8) and ES256 (-7), requires user verification, requests no attestation
and no extensions, and uses the draft's RP identifier and the principal as user
handle.

The trusted client serves the page that calls the browser. For the `localhost` RP it
listens only on 127.0.0.1, at a path carrying a one-time random token, and accepts
only `Host: localhost:<port>` and the exact origin. The first load of that path
consumes the token and hands the page a second random secret, which the single
response must carry; any later load gets an error. Another local user who reads the
URL first therefore takes the ceremony down instead of injecting a response, and the
founder sees the failure. For an HTTPS RP it uses the name and certificate the person configured,
self-signed and locally trusted or an ordinary one, with the same token and single
response.

From the relayed response the client derives and checks itself: client data type
`webauthn.create`, the exact challenge and origin, no cross-origin flag; attestation
format `none` with an empty statement; the RP identifier hash; user presence, user
verification and attested-data flags; no extension data; backup state not set without
backup eligibility; the counter, AAGUID, credential identifier (1 to 1023 bytes) and
COSE key (an Ed25519 key that is not a weak point, or a P-256 point on the curve). The coordinator runs the
full verifier on the same response, and admission refuses unless its result equals
these fields.

These challenge and record domains are this profile's own, so the coordinator needs a
new wrapper around Passki for them; the audited laboratory wrapper does not cover them
and its audit is repeated for the new one.

The **registration record commitment** is SHA-256 over ASCII
`vivac.team.bootstrap.registration-record.v1`, one zero byte, the registration
challenge, the response's unsigned 32-bit length and the response. Both sides compute
it; the client refuses a Registration frame that disagrees.

**RP identifier risk.** With `localhost`, any page on any local port is ordinary web
content that can ask the browser for a `localhost` passkey, the browser names every
such request "localhost", and organizations share that RP identifier. A registration
response with attestation `none` can be forged by anyone who knows the challenge. The
token, the exact Host and Origin checks, the loopback-only listener and the single
response limit who can deliver one; the final assertion requires fresh user
verification on a challenge bound to this proposal. Anyone wanting a passkey isolated
from other local pages uses the HTTPS option. The RP identifier covers every port, so
a later ceremony may use another port; each ceremony binds its own origin.

## Final proposal

The draft's fields, with domain `vivac.team.bootstrap.proposal.v1` instead, followed by:

| Field | Encoding |
|---|---|
| Draft commitment | 32 bytes. |
| Candidate signature | 64 bytes. |
| Registration context | 32-byte nonce, issuance as unsigned 64-bit. |
| Credential identifier | 16-bit length, then 1 to 1023 bytes. |
| COSE key | 16-bit length, then at most 256 bytes. |
| Algorithm | Signed 32-bit: -8 or -7. |
| Counter | Unsigned 32-bit. |
| Backup eligible, backup state | One byte each, 0 or 1. |
| AAGUID | 16 bytes. |
| Attestation format | One length byte, then `none`. |
| Registration record commitment | 32 bytes. |
| Final context | 32-byte nonce, issuance as unsigned 64-bit. |

The **proposal commitment** is SHA-256 of the proposal. Decoders refuse truncation,
trailing bytes, out-of-range lengths and values and non-canonical identifiers;
re-encoding reproduces the bytes. They check no clock; expiry is checked by the live
ceremony only.

## Acceptances and final evidence

Before either acceptance the trusted client shows the person what it binds, and asks
for two separate confirmations in the terminal:

1. **As the organization:** the organization identifier, the root key's fingerprint
   (the one the organization publishes), the server endpoint and pin, and the complete
   grant plan, including every "none". The root key then signs ASCII
   `vivac.team.bootstrap.organization-acceptance.v1`, one zero byte, the organization,
   the operation and the proposal commitment.
2. **As the first principal:** the principal, the device and its key's fingerprint,
   the passkey's RP identifier and origin, and the same grant plan. The device key then
   signs ASCII `vivac.team.bootstrap.principal-acceptance.v1`, one zero byte, the
   organization, the operation, the principal, the device, the credential and the
   proposal commitment.

The device key also signs the **final possession**: ASCII
`vivac.team.bootstrap.final-possession.v1`, one zero byte, the organization, the
operation, the device, the credential and the proposal commitment. It proves the key,
not the person; the human evidence is the terminal confirmation and the final
assertion.

The **final assertion challenge** is SHA-256 over ASCII
`vivac.team.bootstrap.assertion.v1`, one zero byte and the proposal commitment. The
client computes it and refuses an Assert frame that differs. The request allows only
the registered credential and requires user verification. The client checks the
client data (type `webauthn.get`, challenge, origin), the RP identifier hash, user
presence and user verification flags and the user handle; the coordinator verifies the
signature with the full verifier, under the counter and backup rules of the
[contract](TEAM-BOOTSTRAP.md#state-and-purpose-of-the-final-assertion).

## Admission

The server holds the ceremony privately with its deadline and checks, refusing at the
first failure: the unlock; the draft's pin, endpoint and transport equal its own; root
key and device key differ; the candidate signature; the registration under its
verifier, with the result equal to the proposal's fields; the proposal's draft fields
equal the draft and its contexts equal the ones it issued; both acceptances and the
final possession; the final assertion; the expiry; and that no authority store exists.

It then commits, in one durable transition, a format-7 store with the organization, the
first principal and its signing binding, the passkey association with its successor
counter and backup state, the grants exactly as the proposal states them, the consumed
code and the complete evidence. The grants are checked for equality with the proposal,
every empty set included, before the commit. Acknowledgement follows the commit.

## Storage format 7

[Format 6](TEAM-CHECKPOINT-BINDING.md#storage-format-6) with metadata version 7 and a
one-row `bootstrap` table holding: the draft, the candidate signature, the registration
context, the registration response, the final context, the proposal, the three
signatures, the assertion response and the successor counter and backup state. Passkey
state is not a separate mutable table; it is derived from this record by replay.
Formats 2 to 6 and 7 refuse each other.

The **evidence commitment** is SHA-256 over ASCII `vivac.team.bootstrap.evidence.v1`,
one zero byte, the organization acceptance, the principal acceptance and the final
possession (64 bytes each, no length), the registration response and the assertion
response (each preceded by its unsigned 32-bit length), the successor counter (unsigned 32-bit) and the successor
backup state (one byte). The **revision-0 checkpoint digest** is SHA-256 over ASCII
`vivac.team.authority.bootstrap.v1`, one zero byte, the proposal commitment and the
evidence commitment. The founder's client computes it, keeps it as its first accepted
checkpoint and keeps the evidence.

Opening a format-7 store replays the bootstrap record with no clock: every signature,
the registration and the assertion under the full verifier, and the derived fields.
A record that does not verify refuses to open. The coordinator also keeps comparing
against its retained checkpoint, as before. Replay needs the Linux x86_64 verifier, so a
format-7 store can be opened only there; [SERVER-PLATFORMS](SERVER-PLATFORMS.md) says
so.

## Transport version 3

[Transport version 2](TEAM-CHECKPOINT-BINDING.md#transport-version-two) with ALPN
`vivac-team/3`, over a format-7 store. Everything else is unchanged.

## What this profile does not provide

No recovery custodian and no content key: those need their own acts signed by the root
key. No admission of further members, which needs invitations. If the coordinator lies
about the final assertion at the moment of the ceremony, the client cannot see it; it
can only see that the passkey key bound in the proposal is the one it derived. The
retained evidence lets the coordinator's own replay and any later reader with the
verifier re-check it.

## Test vectors

Identifiers, device key and pin are those of the
[transport vectors](TEAM-TRANSPORT.md#test-vectors). The registration and assertion
responses below are placeholders that exercise the commitments, not authenticator
output; real responses belong to the implementation's recorded tests.

| Item | Value |
|---|---|
| Operation (text) | `01jx000000000000000000b0t1` |
| Root key seed | `404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f` |
| Root public key | `2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d` |
| Endpoint, RP, origin (text) | `10.16.100.16:7443`, `localhost`, `http://localhost:47100` |
| Grant bytes | `0f 00 01 01 00 00 00 00` |
| Client nonce, expiry | 32 bytes of `5a`; 1797000900 |
| Registration context | 32 bytes of `11`; 1797000010 |
| Registration response (text) | `{"type":"public-key","id":"vector"}` |
| Credential identifier | `101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f` |
| COSE key | `a40101032720062158207d4d0e7f6153a69b6242b522abbee685fda4420f8834b108c3bdae369ef549fa` |
| Algorithm, counter, backup, AAGUID | -8, 0, 0 and 0, sixteen zero bytes |
| Final context | 32 bytes of `22`; 1797000100 |
| Assertion response (text) | `{"type":"public-key","id":"vector-assertion"}` |
| Successor counter, backup state | 1, 0 |
| Bootstrap code | `c0c1c2c3c4c5c6c7c8c9cacbcccdcecf`, shown `r30w-5gy4-rq3c-fj69-sb5w-skee-sw` |
| Unlock exporter, challenge | the transport vectors' exporter value; 32 bytes of `33` |

| Result | Value |
|---|---|
| Draft (371 bytes) commitment | `51a6f4c8a3647c2238c2e1ec7b4044c698b1c8c720818e04a3d1cb69460a0820` |
| Candidate signature | `7b27f8674d18aaebb27a6e62c5ae86b54a45b8d32515cb9cdb6a250fb2f94378fefb0d93f1c409ca7abb8fc3f4e1d611cae061be80904e3c184bbf3551e21902` |
| Registration challenge | `a7c4632055407343461396a2a56e9c1c283f530c82619c0c1aeb73841e94040a` |
| Registration record commitment | `f80cfac839efdee345948dd4b968f280770a1ffdfb25729827b272c77e694f5d` |
| Proposal (691 bytes) commitment | `6d90c5237432fb985b78848e1ce08d043bbded0ad16f0fb38e0fa52b1f217cab` |
| Organization acceptance | `1faf63601eeb4c2c9f17213f6dab7886ab0aedb0118628b824af3a6918383e1429387af919e5c2baca340211bfabb599e09ea521fa668aaec0d41b7435268a02` |
| Principal acceptance | `ff7acdaf42b445a659ce5d777a796c5d3b10775ca6ec223280ac20aecf93893a8689ac038b188974efb2d1c7764701f8137db92fdb83a4420321fefbdb83a50b` |
| Final possession | `614d3981927f4f8197edee78b9f07c561ec2275824534a139686d561331dcd16fe8a0fd068db173d19399f7473c25d52b28e02a70f811ea8f8724b283dbed202` |
| Assertion challenge | `0b592185f2fbd3ecf312588f45f86f9a785288e7d175dec53d10e14a67825108` |
| Evidence commitment | `50082b4da0d078ef1a64c6cd46784df7122568a29127fef00f964f2041b01237` |
| Revision-0 checkpoint | `42c53630ac813182e65c7ec7d64d4e8cf65639704076a4147860927e17b44c2c` |
| Unlock MAC | `77ca0f8994a6973057c7e93cb74cd6ba1d33f940ea1914973a7dcf5341e8adcf` |

Root fingerprint: `b4161616f919c8ed9e5149a1b51e0b0b15f98177d13b1cbe9f51b49ba483dac6`,
shown `pgb1-c5qs-374e-v7jh-96gv-a7gb-1caz-k0bq-t4xh-sfmz-a6t9-q943-vb30`.

**Inputs the decoders refuse**, each derived from the vectors above by one change:

| Change | Refused by |
|---|---|
| Draft or proposal one byte short, or one byte longer | Draft and proposal decoders |
| Profile version 2 | Draft decoder |
| Transport `vivac-team/2` | Draft decoder |
| Root key equal to the device key | Draft decoder |
| Uppercase letter in an identifier | Draft decoder |
| Endpoint port `07443`, or uppercase host | Draft decoder |
| Origin `http://localhost:80`, `http://localhost`, or `https://example.test:443` | Draft decoder |
| User verification 0 | Draft decoder |
| Capability bit 4 set, delegation 1, project, governance, recovery or custody byte 1 | Draft decoder |
| Credential identifier of 0 or 1024 bytes; COSE key of 257 bytes | Proposal decoder |
| Algorithm -257 | Proposal decoder |
| Backup state 1 with backup eligible 0 | Proposal decoder |
| Attestation format `packed` | Proposal decoder |
| Proposal whose draft fields differ from the draft in any byte | Admission |
| Draft pin, endpoint or transport different from the server's own | Admission |
| Registration or final context different from the one the server issued | Admission |
| Draft expiry more than 1,020 seconds after the server's clock | Admission |
| Any acceptance or possession signed over another proposal commitment | Admission |

The implementation adds frame vectors and recorded end-to-end ceremonies.

## Review

Accepted only after independent review and the maintainer's approval. The terminal
display is judged by a person before it is built. After acceptance, a change to any
field, domain, label, limit or rule needs a new version.
