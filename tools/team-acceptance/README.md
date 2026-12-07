# Team transport acceptance bench

Scripts that run the real `vivac-server` and the laboratory client
`vivac-team-acceptance` against each other and say, in one line per scenario,
whether the transport profile held under load, under crashes and under a
wrong server. They are a lab, not product: the server they run is built with
the `fixture-trust` feature and reads a published fixture, so **never deploy
it as a service**.

The scripts never use `sudo`, never install anything or register a service,
and never write outside the working directory you give them.

## What is here

| Script | Does |
|---|---|
| `build-linux.sh` | Builds `vivac-server` (with `fixture-trust`) and `vivac-team-acceptance` for `x86_64-unknown-linux-musl`, statically linked, in a `rust:1.89` container. |
| `server.sh` | Starts, stops and kills one server in a directory, by pid file. |
| `concurrent-clients.sh` | Scenario 1. |
| `kill-loop.sh` | Scenario 2. |
| `old-store-copy.sh` | Scenario 3. |
| `interceptor.sh` | Scenario 4. |
| `measurement.sh` | Scenario 5. |
| `lib.sh` | Shared by the scenarios. Sourced, never run. |

The scenarios need `bash`, `awk`, `od`, `sed`, `ps` and `nohup`, which a stock
Ubuntu has. The tool itself builds and runs on Linux, macOS and Windows, so a
client can run anywhere; the server and the scenarios are Linux.

## Build

```sh
tools/team-acceptance/build-linux.sh <out-dir>
```

needs Docker and writes `vivac-server`, `vivac-team-acceptance` and
`SHA256SUMS` into `<out-dir>`. The container installs the musl target and
`musl-tools` for itself; the host gets nothing. For a macOS or Windows client,
build the tool natively with `cargo build --release -p vivac-team-acceptance`
into a directory of its own.

## Run a scenario

Every scenario takes the same options and makes its own run directory,
`<work>/<scenario>/`, which must not exist yet:

```sh
tools/team-acceptance/kill-loop.sh --bin <out-dir> --work <work> --listen 0.0.0.0:7443
```

The last line printed, and the file `<work>/<scenario>/verdict`, read
`PASS <scenario>: ...` or `FAIL <scenario>: ...`. The exit status is 0 for a
pass. A failed run keeps everything it wrote, so its logs can be read.

| Option | Meaning |
|---|---|
| `--bin <dir>` | Directory with the two binaries. |
| `--work <dir>` | Working directory. The server's state lives under it, so it should be on the filesystem you want tested (ext4, not a network mount). |
| `--listen <addr>` | Address the server binds. Default `127.0.0.1:7443`. |
| `--local-addr <addr>` | Address clients on the server host use. Derived from `--listen` (`0.0.0.0` becomes `127.0.0.1`). |
| `--addr <addr>` | Address remote clients use. Default: the local one. |
| `--remote-client <cmd>` | A command that runs the tool somewhere else, split on spaces, for example `ssh laptop ~/bin/vivac-team-acceptance` or `docker exec client /bin/vivac-team-acceptance`. Its standard output comes back to the script. |
| `--remote-fixtures <dir>` | The fixture directory as that remote command sees it. Run `vivac-team-acceptance fixture --out <dir>` on the remote side once; the fixture is the same everywhere. |
| `--watch-client`, `--watch-fixtures` | The same for the watching client of scenario 1. Default: the remote one. |
| `--count`, `--pause-ms`, `--kills`, `--delay-min`, `--delay-max`, `--seed`, `--watch-secs` | Scenario sizes, below. |

Paths and commands must not contain spaces. A server holds at most 1024
operations in one state, and each scenario starts a fresh state, so a scenario
never reuses another's.

## What each scenario proves

**Scenario 1, `concurrent-clients.sh`.** Three clients at once on one server:
device 1 submits from this host, device 2 submits through `--remote-client`,
device 3 watches through `--watch-client`. It passes when both submitters had
every operation admitted exactly once, the server's revision rose by exactly
the number of operations sent (none skipped, none repeated), and the watcher's
last revision is the final one. Conflicts between the two writers are expected
and are retried; the count is in the verdict. `--count` is per submitter
(default 300), `--watch-secs` the watcher's limit (default 90). A local
watcher is stopped with `SIGTERM`; a remote one runs to its limit.

**Scenario 2, `kill-loop.sh`.** One client submits 900 operations back to
back (`--pause-ms` adds a wait after each) while the script `kill -9`s the server and starts
it again `--kills` times (default 20) after a random delay between
`--delay-min` and `--delay-max` milliseconds (default 50 to 400).
`--seed` repeats a sequence of delays. The client reconnects and resends the
same bytes when it loses an answer or gets result code 5. It passes when the
client's own check holds (every operation admitted exactly once, no revision
that went down), the revision rose by exactly 900, the client had to
reconnect, and the server starts every time. `kills.log` records the delay
and the retained checkpoint's revision at each kill. If the workload ends
before the last kill the run fails and says so: raise `--count` or
`--pause-ms`.

**Scenario 3, `old-store-copy.sh`.** The server runs 20 operations, stops, and
its store is copied; it runs 20 more; then the old copy of `store/` is put
back, leaving the retained checkpoint of the last run in place. It passes when
the server refuses to start on it (it exits on its own with a nonzero status
and never listens), and a control then shows the cause: with the current store
restored, the same server starts and reports the same revision.

This proves the store and the retained checkpoint guard each other, not more.
A copy of the whole state directory, checkpoint included, is consistent, and
the server starts on it: the server alone cannot tell. Detecting that rollback
falls to clients that keep their last accepted authority revision, which needs
the authority read profile that the transport does not carry yet.

**Scenario 4, `interceptor.sh`.** Servers A and B are made from the same
fixture trust and differ only in their TLS keys. B listens on A's port plus
one. It passes when a client with A's pin reaches A, a client with B's pin
reaches B, and a client with A's pin against B (and B's against A) refuses the
server as untrusted during the handshake, before it sends any frame. With
`--remote-client` the refusal is checked from there as well.

**Scenario 5, `measurement.sh`.** One client submits `--count` operations
(default 500) back to back. The verdict lists the round trip of an admission
(minimum, median, 99th percentile, maximum, mean, in microseconds) and the
server's resident memory before and after, with its peak. It sets no
threshold: the numbers are the result, and they describe the machine they ran
on. With `--remote-client` a second series goes through that command.

## The client tool

```text
vivac-team-acceptance fixture --out <dir>
vivac-team-acceptance session --addr <a> --pin <p> --device <n> --fixtures <dir>
vivac-team-acceptance submit  --addr <a> --pin <p> --device <n> --fixtures <dir> --count <k>
vivac-team-acceptance watch   --addr <a> --pin <p> --device <n> --fixtures <dir>
vivac-team-acceptance expect-refused --addr <a> --pin <other pin>
```

It writes one JSON object per line to standard output, or appends to `--log`;
`submit` ends with a `summary` line whose `ok` field is the result of its own
check. The exit status is 0 passed, 1 failed, 2 wrong usage. The device seeds
are the public RFC 8032 test keys, so no fixture protects anything.
