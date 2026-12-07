# vivac-server

The organization's coordinator. On Linux it serves the [team transport
profile](../../docs/TEAM-TRANSPORT.md) in the version the [checkpoint-binding
profile](../../docs/TEAM-CHECKPOINT-BINDING.md#transport-version-two) defines:
TLS 1.3 with a pinned server key, device sessions bound to the TLS channel, and
signed authority changes admitted into the durable store by a single owner
thread. Each change is signed for the revision and checkpoint digest of the
history it extends, so the store is format 6 and the transport is version 2:
ALPN `vivac-team/2` is the only name offered, and Submit kinds 4 (change,
version three) and 5 (credential revocation, version two) are the only ones
decoded. Kinds 2 and 3 of the earlier version are answered with result code 3.

It is not a deployable service yet. No first-trust bootstrap exists, so a store
can only be created from published test fixtures, with the non-default
`fixture-trust` feature; a default build's `run` refuses with no source of first
trust. Invitations, enrollment and recovery have to compose with this transport
before it is offered ([server platform contract](../../docs/SERVER-PLATFORMS.md)).
Outside Linux the binary reports that its store is unsupported and exits.

- `vivac-server init --state <dir>` creates the TLS identity and prints the pin.
- `vivac-server run --state <dir> --listen <address>` serves in the foreground
  until interrupted, finishing the admission in progress. It keeps the last
  accepted checkpoint beside the store and refuses to start on an older or
  different history.

A request signed for a history this store does not hold is refused with result
code 3, whether its revision is the current one, an older one or one the store has
not reached. The server counts these refusals apart from policy refusals and
conflicts and writes one line for each to its standard error, naming the reason
and the count and nothing of the request. Only the fork at the client's own
revision is visible to the client, which stops there; the others reach it as an
ordinary refusal.

The non-default `fork-lab` feature is for the acceptance bench alone. A process
built with it and started with `VIVAC_FORK_LAB=lie` in its environment shows
sessions a digest it does not hold in Session and Advanced, so a client that signs
for what it was shown meets another digest in its Outcome. Admission is unchanged:
nothing signed for the shown digest is admitted. Never part of a release build.

The durable module is included only here, outside the product's runtime and
artifact SQLite process. The product's manifest and dependency policy remain
separate. See the [storage contract](../../docs/TEAM-AUTHORITY-STORAGE.md) for the
trust model, checkpoint limitations, transaction requirements and Linux VFS
boundary.

The pending-enrollment experiment reuses the product's proof parser and strict
verifier. Its local error adapter supplies diagnostics only. Pending challenges
and possession observations do not enroll a device, consume a nonce or authorize
an account. Their cache is outside the authority checkpoint; see the storage
contract before interpreting a historical observation.

The [approval requirements](../../docs/DEVICE-ENROLLMENT-ASSERTIONS.md) describe
the separate verification boundary still needed before device admission. The
experimental Passki/Graviola assertion profile uses public signing fixtures;
it exposes no approval command and does not establish human interaction. Its
declared Linux CPU profile, strict input bounds and in-memory ceremony state
are part of the experiment, not a production enrollment service.

Run the Linux tests with a private temporary directory on the supported local
filesystem. Compilation and native tests must use the workspace Rust coordinator
where required. Keep source snapshots fixed for each verification run and retain
failed runs as well as passing ones. Resource limits and network isolation belong
to the runner; this crate does not configure the host or install a service.
