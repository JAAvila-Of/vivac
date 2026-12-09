# Team signing in device custody

This contract fixes which team messages the platform custodies sign, with which key,
and what each custody checks before signing. Until now a protected key signed only
its [enrollment proof](DEVICE-ENROLLMENT-PROOFS.md) on Windows and macOS, and on
Linux only the custody's own possession proofs. The
[bootstrap profile](TEAM-BOOTSTRAP-PROFILE.md), the
[transport](TEAM-TRANSPORT.md) and the
[checkpoint-bound requests](TEAM-CHECKPOINT-BINDING.md) need more: a device key
signing six team messages, and an organization root key signing one.

**What is implemented.** The pure codec (dispatch, decoders, self-binding check and
the closed domain scan) is in `vivac-team-core`. Windows and macOS custody implement
this contract: the root package, typed signing with the device and root keys, the
self-binding against the authenticated payload, the root receipt and the vectors
below. Linux implements the [signing protocol](LINUX-TEAM-SIGNING.md) for the
device key. **What remains.** The Linux root credential; the product signer that
replaces the team client's laboratory signer; and the commands that create and use
a root package, which arrive with `vivac team`.

The three platforms are covered together. Windows and macOS keep their existing
custody and add a separate root package. Linux adds a
[signing protocol over its local endpoint](LINUX-TEAM-SIGNING.md) and a root
credential in its account store.

## Two keys, two purposes

- **The device key** is the key of the [device-key contract](DEVICE-KEYS.md). Its
  formats do not change by a single byte. It signs the team messages in the first
  table below, and still signs its enrollment proof through the existing,
  separate entry point.
- **The organization root key** is an Ed25519 key in its own package, never in a
  device package. It signs only the organization acceptance. On Linux, and only
  there, its custody also signs its own possession proofs, the
  [creation binding](LINUX-CREATION-BINDING.md) and the
  [endpoint proof](LINUX-ENDPOINT-PROOF.md), as the bootstrap profile allows. Those
  are built inside the custody and never reach it as a request.

A root package carries a 16-byte credential identifier, like a device package. It
names the package locally: the Linux store directories, the macOS keychain account,
the receipt. It is not a team identifier and appears in no team message. The root
package has no device identifier, because it is not a device.

## Allowed messages

The device key signs these messages, and no others, through the team path:

| Code | Message | Domain, with its zero byte | Domain bytes | Message bytes |
|---|---|---|---|---|
| 1 | Bootstrap candidate | `vivac.team.bootstrap.candidate.v1` | 34 | 66 |
| 2 | Principal acceptance | `vivac.team.bootstrap.principal-acceptance.v1` | 45 | 207 |
| 3 | Final possession | `vivac.team.bootstrap.final-possession.v1` | 41 | 177 |
| 4 | Session | `vivac.team.session.v1` | 22 | 222 |
| 5 | Change request, version three | `vivac.team.change.v3` | 21 | 218 to 245 |
| 6 | Credential revocation, version two | `vivac.team.credential-revocation.v2` | 36 | 258 |

The organization root key signs this one:

| Code | Message | Domain, with its zero byte | Domain bytes | Message bytes |
|---|---|---|---|---|
| 16 | Organization acceptance | `vivac.team.bootstrap.organization-acceptance.v1` | 48 | 132 |

The codes are this contract's names for the messages; the Linux protocol carries them
on the wire. The lengths follow from the layouts in the bootstrap profile, the
transport and the checkpoint-bound requests, and the vectors there reproduce them.

## Dispatch

A signer reads the message's domain first: the full ASCII domain **and its zero
byte**, compared with every entry of the key's table. Exactly one entry must match.
Only then does it apply that domain's decoder, which requires the exact length
(for a change request, the length its action tag implies) and re-encodes to the
same bytes. Truncation, trailing bytes, noncanonical identifiers or out-of-range
values refuse, as in each message's own profile. Dispatch and decoding touch no
key and happen before any native work.

Length cannot choose the domain: a 222-byte session message falls inside the 218
to 245 bytes of a change request. A prefix comparison without the zero byte cannot
either, since a future domain could extend an existing one. Dispatch by full domain
makes every other domain a refusal.

The decoded value is a sealed type that only the decoder constructs:
`DeviceTeamMessage` for the device table, `OrganizationAcceptance` for the root
table. Signing entry points take one of these types, never a byte slice, and the
bytes signed are the decoder's own canonical bytes. The Windows and macOS custody
entry points follow this rule today. The team client's laboratory
`DeviceSigner::sign`, which takes a 222-byte array, is not yet replaced; until the
product signer is implemented it serves only the in-memory fixture.

## Self-binding

Where a message names the signing device and credential, they must be the custody's
own, compared in the canonical 26-character encoding before signing:

| Message | Device bytes | Credential bytes |
|---|---|---|
| Principal acceptance | 123–148 | 149–174 |
| Final possession | 93–118 | 119–144 |
| Session | 74–99 | 100–125 |
| Change request, version three | 73–98 | 99–124 |
| Credential revocation, version two | 88–113 (signing device) | 114–139 (signing credential) |

The custody's own identifiers are the ones it authenticates, never a public file:

- **Windows:** the device and credential inside the decrypted DPAPI payload. The
  file outside it holds only the wrapper, a length and the protected blob.
- **macOS:** those inside the keychain item's payload, read under the profile's
  checks, not the public manifest.
- **Linux:** the admission record and the protected comment the native agent
  returns, which must agree.

A revocation's target device and credential may be any. The organization, principal
and actor are not checked by the custody: a device key does not know them, and the
same key can serve more than one organization. The authority that admits the message
checks them against its registry.

Two messages name no device. The **bootstrap candidate** signs an opaque 32-byte
draft commitment, so only its domain bounds it; the trusted client computes that
commitment from the draft it built itself. The **organization acceptance** names the
organization, the operation and the proposal commitment; the root key belongs to no
device, and its organization is checked by the founder's confirmation and by
admission.

## What the team path never signs

Every domain outside the key's table refuses before native work, whatever its
length. The list below names every other `vivac.` domain in the repository, so the
refusal tests can run each one:

| Kind | Domains |
|---|---|
| Signed through their own entry points | `vivac.device.enrollment-proof.v1`; on Linux `vivac.local.creation-binding.v1` and `vivac.linux.endpoint-proof.v1`, built only inside the custody |
| Superseded team requests | `vivac.team.change.v1`, `vivac.team.change.v2`, `vivac.team.credential-revocation.v1` |
| Signed in laboratory and enrollment profiles | `vivac.device.additional-endorsement.v1`, `vivac.device.final-confirmation.v1`, `vivac.bootstrap.organization-acceptance-probe.v1`, `vivac.bootstrap.principal-acceptance-probe.v1` |
| Bootstrap digests and MAC inputs | `vivac.team.bootstrap.draft.v1`, `vivac.team.bootstrap.proposal.v1`, `vivac.team.bootstrap.registration.v1`, `vivac.team.bootstrap.registration-record.v1`, `vivac.team.bootstrap.assertion.v1`, `vivac.team.bootstrap.evidence.v1`, `vivac.team.bootstrap.unlock.v1`, `vivac.team.authority.bootstrap.v1`, `vivac.team.organization-root.v1` |
| Other digests and records | `vivac.device.candidate-reference.v1`, `vivac.device.additional-admission.v1`, `vivac.device.additional-assertion.v1`, `vivac.device.additional-context.v1`, `vivac.device.enrollment-assertion.v1`, `vivac.device.registered-additional-policy.v1`, `vivac.passkey.configuration.v1`, `vivac.passkey.final-confirmation.v1`, `vivac.passkey.public-state.v1`, `vivac.passkey.registration-challenge.v1`, `vivac.passkey.registration-record.v1` |
| Laboratory digests | `vivac.bootstrap.draft-probe.v1`, `vivac.bootstrap.proposal-probe.v1`, `vivac.bootstrap.acceptance-draft-probe.v1`, `vivac.bootstrap.acceptance-proposal-probe.v1` |
| Fixture trust | `vivac.team.authority.fixture.v1`, `vivac.team.authority.fixture.v2`, `vivac.team.authority.registered-fixture.v1`, `vivac.team.authority.registered-fixture.v2`, `vivac.team.authority.enrollment-fixture.v1`, `vivac.fixture.additional-device-policy.v1` |
| Linux custody launch and offer digests | `vivac.linux.keeper-admission.v1`, `vivac.linux.keeper-offer.v1`, `vivac.linux.keeper-pre-unlock-restricted.v1`, `vivac.linux.keeper-active-restricted.v1`, `vivac.linux.keeper-permit-active-restricted.v1`, `vivac.linux.keeper-reopened-active-restricted.v1` |
| Probe tools | `vivac.native-store.probe.v1`, `vivac.native-store.signature-fixture.v1`, `vivac.native-key-store-probe.v1`, `vivac.native-key-store-probe.fixture.v1` |
| Key payloads, wrappers and keychain services | `vivac.device-key.v1`, `vivac.dpapi-key.v1`, `vivac.organization-root-key.v1`, `vivac.dpapi-root-key.v1`, and the services `org.vivac.device-key.v1` and `org.vivac.organization-root.v1`, whose tails the scan reads as `vivac.device-key.v1` and `vivac.organization-root.v1` |
| Names that are not cryptographic domains | `vivac.claude.opening.v1`, `vivac.claude.opening.v2`, `vivac.session-folder.v1`, `vivac.session-log.v1`, `vivac.artifact-checks.v1` |
| The other key's table | The organization acceptance with a device key; codes 1 to 6 with the root key |

**Keeping the list closed.** A workspace test in `crates/team-acceptance`, which is
never published, scans the repository's `src`, `crates`, `tools`, `tests`, `docs`
and `.github` directories and its root-level files. Every match of
`vivac\.[a-z0-9-]+(\.[a-z0-9-]+)*\.v[0-9]+` must be in the allowed tables or in this
list. For every match of the broader `vivac\.[A-Za-z0-9_.-]*\.[vV][0-9]+`, the
same text must match the first pattern in full, so a versioned name with an
underscore or an uppercase letter fails instead of escaping the scan. The published
codec does not read the repository, so it keeps working when packaged. A new domain
therefore enters this document, as an allowed message or a refusal, in the same
change that introduces it. The allow-list itself does not depend on the scan:
anything not in the key's table refuses.

The other direction holds too. The enrollment entry points never sign a team
message. `prove` cannot receive a message at all: it builds the enrollment bytes
itself from a validated challenge, so those bytes always start with the enrollment
domain. The Linux `SigningIdentity::new` accepts only messages that start with that
full domain and its zero byte.

## Organization root key on Windows

The root package is its own private directory, prepared and published with the
device package's rules, containing exactly one member, `organization-root-key.bin`.
Its wrapper is ASCII `vivac.dpapi-root-key.v1` followed by a zero byte (24 bytes),
then a four-byte big-endian protected-blob length and exactly that many bytes; the
whole file is at most 16 KiB. The wrapper magic is the DPAPI optional entropy.

The plaintext payload is exactly 79 bytes: ASCII `vivac.organization-root-key.v1`
followed by a zero byte (31 bytes), the 16-byte credential identifier and the 32-byte
Ed25519 seed.

A root file presented as a device file fails three times over: the wrapper magic
differs, DPAPI refuses the other entropy, and the device payload parser accepts only
84 bytes starting with `vivac.device-key.v1` and its zero byte. The same holds the
other way. A directory with `device-key.bin` is not a root package, and a directory
with both members is neither.

## Organization root key on macOS

The root package is its own private directory, under the macOS keychain profile's
rules, with its own file-based keychain `organization-root.keychain` (or its native
`-db` form, never both), the native lock marker for that name, and the manifest
`organization-root.json`. The markers follow the rule the device store already
relies on, the first four bytes of the name's SHA-1 in uppercase hexadecimal:
`.fl24F431B5` for `organization-root.keychain` and `.fl480A40EC` for
`organization-root.keychain-db`. The native acceptance test lists a real root package
and asserts that the marker the framework wrote is the one for the database name it
produced. On the systems tested the framework produced only the `.keychain` form,
so the marker for the `-db` form is fixed by the rule alone, as the device store's
is. The keychain item uses service
`org.vivac.organization-root.v1` and the credential identifier as account, and holds
the same 79-byte payload as Windows, without a wrapper.

The manifest is strict JSON, at most 2 KiB, unknown and duplicate fields refused,
with exactly: `version` (1), `credential_id`, `public_key` (lowercase hex) and
`database_digest`. It has no `device_id`. The device manifest `device-key.json` and
service `org.vivac.device-key.v1` are unchanged. Each loader refuses the other's
members, looks up only its own service, and accepts only its own payload length and
marker.

The root keychain has its own passphrase, entered with the same terminal rules. It
must be unlocked before a signature is requested: signing never prompts, and the
founder's terminal confirmations come first.

## Receipts

A root receipt reports `credential_id`, `public_key`, the **root fingerprint** as the
bootstrap profile defines it (64 characters in groups of four), `protection` and
`status` `local_key_only`. It is not a device receipt and has no `device_id`. The
fingerprint is what the organization publishes; a shortened form is never shown as
the comparison value.

## Linux

The Linux custody signs through the
[team signing protocol](LINUX-TEAM-SIGNING.md) on its existing local endpoint, with
the same tables, dispatch and self-binding, checked by both the client and the
custodian. A root credential lives in the same account store with its own record and
package versions, described there.

## Who may ask

A signature request comes from the trusted client of the same operating-system user.
The tables are correctness inside the binary, not a barrier against another process
of that user: on Windows any such process can decrypt the DPAPI payload, and on Linux
any process of the account can reach the endpoint. A signature proves the key, not a
person; the human evidence of the bootstrap is the terminal confirmations and the
final passkey assertion, and the trusted client obtains those before it asks.

## Test vectors

The messages and signatures are those of the
[bootstrap](TEAM-BOOTSTRAP-PROFILE.md#test-vectors),
[transport](TEAM-TRANSPORT.md#test-vectors) and
[checkpoint-binding](TEAM-CHECKPOINT-BINDING.md#test-vectors) vectors: a custody given
the vector seed must produce the same signatures through the team path, the
organization acceptance with the bootstrap vectors' root key seed.

**Root key payload.** The 79-byte payload for credential identifier
`01jx000000000000000000cred` and the bootstrap vectors' root key seed:

| Item | Value |
|---|---|
| Payload | `76697661632e6f7267616e697a6174696f6e2d726f6f742d6b65792e763100` (marker with its zero byte), then `019740000000000000000000000661cd` (credential identifier) and `404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f` (seed) |
| Windows wrapper (24 bytes) | `76697661632e64706170692d726f6f742d6b65792e763100` |
| Public key | `2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d` |
| Receipt fingerprint | `pgb1-c5qs-374e-v7jh-96gv-a7gb-1caz-k0bq-t4xh-sfmz-a6t9-q943-vb30` |

The DPAPI blob and the keychain database are not reproducible, so there is no
package vector; the tests build a package from this payload and check what it
reports and signs. The macOS manifest has no vector either, since its digest
covers the keychain database; its field set is the one above.

**Inputs the signers refuse**, each from a vector message by one change:

| Change | Refused by |
|---|---|
| A session message with its domain replaced by `vivac.team.change.v3` and its zero byte | Change decoder |
| A change request whose domain lacks its zero byte | Dispatch |
| Each message one byte short or one byte longer | That message's decoder |
| Device or credential bytes of another credential, for each row of the self-binding table | Self-binding |
| The organization acceptance offered to the device key | Dispatch |
| Each device-table message offered to the root key | Dispatch |
| Each domain in the refusal list, followed by the bytes of a valid message | Dispatch |
| The enrollment bytes `prove` builds from a valid challenge, offered to the team path | Dispatch |
| Each team message offered to the Linux `SigningIdentity::new` | Enrollment constructor |
| A root file renamed `device-key.bin`, and the reverse | Windows loader |
| A root package directory given to the device loader, and the reverse | Windows and macOS loaders |
| A keychain item stored under the other kind's service | macOS loader |
| An 84-byte payload in a root item, and a 79-byte payload in a device item | macOS loader |
| A root manifest with `device_id`, or `version` 2 | macOS loader |

## Acceptance

- Unit tests run the dispatch, decoders, self-binding and refusals on every platform
  in CI, with the vectors above and the closed-list scan.
- Windows runs the root package's creation, loading and signing in CI, and the
  cross-entropy refusals with the real DPAPI provider.
- macOS runs the root package and its cross refusals on the hosted runner and on the
  disposable account of the
  [macOS profile](DEVICE-KEYS.md#development-isolation), never against a
  maintainer's keychains.
- Linux runs the [protocol's matrix](LINUX-TEAM-SIGNING.md#acceptance) in a virtual
  machine.
- The team clients sign through each platform's custody in the team acceptance runs
  on all three systems.

## Review

Accepted only after independent review and the maintainer's approval. After
acceptance, a change to any table, domain, code, length or rule needs a new version.
