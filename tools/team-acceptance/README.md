# Team transport acceptance bench

Scripts that run the real `vivac-server` and the laboratory client
`vivac-team-acceptance` against each other and say, in one line per scenario,
whether the transport profile held under load, under crashes and under a
wrong server. They run transport version 2 of the
[checkpoint-binding profile](../../docs/TEAM-CHECKPOINT-BINDING.md): every
request the client signs names the revision and checkpoint digest of one notice,
and the server's store is format 6. They are a lab, not product: the server they
run is built with the `fixture-trust` feature and reads a published fixture, so
**never deploy it as a service**.

The scripts never use `sudo`, never install anything or register a service,
and never write outside the working directory you give them.

## What is here

| Script | Does |
|---|---|
| `build-linux.sh` | Builds `vivac-server` (with `fixture-trust`), `vivac-team-acceptance` and `vivac-server-fork-lab` (the server again, also with `fork-lab`) for `x86_64-unknown-linux-musl`, statically linked, in a `rust:1.89` container. |
| `server.sh` | Starts, stops and kills one server in a directory, by pid file. |
| `concurrent-clients.sh` | Scenario 1. |
| `kill-loop.sh` | Scenario 2. |
| `old-store-copy.sh` | Scenario 3. |
| `interceptor.sh` | Scenario 4. |
| `measurement.sh` | Scenario 5. |
| `fork.sh` | Scenario 6. |
| `lib.sh` | Shared by the scenarios. Sourced, never run. |
| `orchestrate.sh` | Runs the scenarios from the operator's machine: copies everything to the server host, serves clients on other hosts, collects the run directories, cleans up. |
| `relay.sh` | Server-side stand-in for a client the server cannot reach. Used by `orchestrate.sh`, not run by hand. |

The scenarios need `bash`, `awk`, `od`, `sed`, `ps` and `nohup`, which a stock
Ubuntu has. The server's state must be on ext4: the server refuses any other
filesystem, a Docker overlay included, so a containerised server needs a
named volume for its working directory. The tool itself builds and runs on Linux, macOS and Windows, so a
client can run anywhere; the server and the scenarios are Linux.

## Build

```sh
tools/team-acceptance/build-linux.sh <out-dir>
```

needs Docker and writes `vivac-server`, `vivac-team-acceptance`,
`vivac-server-fork-lab` and `SHA256SUMS` into `<out-dir>`. The container installs the musl target and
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
| `--count`, `--pause-ms`, `--kills`, `--delay-min`, `--delay-max`, `--seed`, `--watch-secs`, `--max-conflict-run` | Scenario sizes and limits, below. |

Paths and commands must not contain spaces. A server holds at most 1024
operations in one state, and each scenario starts a fresh state, so a scenario
never reuses another's.

## What each scenario proves

**Scenario 1, `concurrent-clients.sh`.** Three clients at once on one server:
device 1 submits from this host, device 2 submits through `--remote-client`,
device 3 watches through `--watch-client`. It passes when both submitters had
every operation admitted exactly once, the server's revision rose by exactly
the number of operations sent (none skipped, none repeated), the watcher's
last revision is the final one. Conflicts between the
two writers are expected: the client waits a random time that doubles on each
further conflict (up to 5 ms, then 10, and so on to a 200 ms cap) and then
rebuilds the request from the newest notice, revision and digest together, and
sends it again. The count and the longest run in a
row are in the verdict, and each writer's `summary` line carries them as
`conflicts` and `longest_conflicts`. The run is reported, not enforced:
this scenario proves correctness under contention, not fairness. Two
writers in a tight loop are far faster than authority changes, which are
made at human pace, so how long one of them can be shut out is outside what
the transport promises, and the wait only spreads the retries without
ordering them. `--max-conflict-run <n>` makes the scenario fail when a
writer's run passes `n`, for whoever wants that bound. `--count` is per submitter (default 300),
`--watch-secs` the watcher's limit (default 90). A local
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

**Scenario 6, `fork.sh`.** The server is the `vivac-server-fork-lab` build,
started with `VIVAC_FORK_LAB=lie` in its environment. It shows every session a
digest its store never had and reports the real checkpoint in each Outcome, so a
client that signs for what it was shown meets another digest at the revision it
signed for. The store behind it is honest and decides against its real history.
It passes when the lying server's digest differs from the one the store retained;
the client signs exactly one request, logs a `fork` line, says on its standard
error that the server reported a different history and exits with status 1,
having admitted nothing; the server logs one fork refusal and no digest; the
store still holds the checkpoint it started with; and the same state, served by
the honest build, shows the retained digest and admits the same client's three
requests. This is the client's stop rule against a real process, not a claim
about who lied: a coordinator that shows two clients two histories is outside
what the transport can detect.

## Run from the operator's machine

`orchestrate.sh` is for the common case where the server host cannot reach
the other machines but the operator's machine can reach all of them. It
needs `bash`, `ssh` and `tar` on the operator's machine, and `docker` for a
`docker:` client.

```sh
tools/team-acceptance/orchestrate.sh \
  --bin <linux-bin-dir> --server user@server-host --listen 10.0.0.5:7443 --out <out-dir> \
  --client docker:alpine \
  --client user@mac --client-bin <macos-bin-dir> \
    --via "ssh -N -R 7443:10.0.0.5:7443 -R 7444:10.0.0.5:7444 -o ExitOnForwardFailure=yes user@mac"
```

It does this, in order, and does the last step even when something failed:

1. Makes a directory on the server host (`--server-work`, default
   `vivac-f2a-<id>` under the login directory, which must not exist) and
   copies the binaries and the scripts into it with `tar` over `ssh`. A
   tool that loses the executable bit on the way, as Windows `tar` does for
   an ELF file, has it put back and says so.
2. Sets each client up where it is described and writes its fixtures there.
3. Starts each `--via` tunnel on the operator's machine.
4. Runs every scenario with its script on the server host. A client the
   server cannot reach is run through `relay.sh`: the scenario asks for it
   as it would for any `--remote-client`, the operator's machine reads the
   request over `ssh`, runs the tool where that client is, and sends the
   output back line by line. The scenario sees the client's output and exit
   status and nothing else, so its checks are the same as run by hand.
5. Collects `<out-dir>/<scenario>/` from the server host (the verdict, the
   client logs, each server's log), plus `driver.log`, the script's own
   output. The servers' `state` directories hold their TLS keys and are left
   out unless you pass `--with-state`. Each client's error output is in
   `<out-dir>/clients/`.
6. Stops every process it started by pid (tunnels, the relay's workers, the
   scenario on the server host and any server left behind, the tool on an ssh
   client), removes the containers it made and the directories it created,
   unless `--keep`.

| Option | Meaning |
|---|---|
| `--bin <dir>` | `vivac-server`, `vivac-team-acceptance` and `vivac-server-fork-lab` built for the server host (see Build). The last is needed only by the `fork` scenario. |
| `--server <target>` | `[user@]host` of the server host. |
| `--ssh-opts "<words>"` | `ssh` options for it, such as `-p 2222 -i <key>`; split on spaces. |
| `--listen <addr>` | Address the server binds there. |
| `--server-addr <addr>` | Address the clients use for the server; default `--listen`. Required when listening on `0.0.0.0`. |
| `--out <dir>` | Where the runs are collected. |
| `--scenarios "<names>"` | Which scenarios to run, default all six, in order. |
| `--opts <name>="<words>"` | Options for one scenario, for example `--opts kill-loop="--kills 5"`. Repeatable. |
| `--client <where>` | `local` (this machine), `docker:<image>`, or an ssh target. At most two: the first is the second writer of scenario 1 and the client of the remote checks of the others; the second is the watcher. A lone one is both. |
| `--client-bin <dir>` | Where that client's `vivac-team-acceptance` is, for its platform; default `--bin`. |
| `--client-ssh-opts "<words>"` | `ssh` options for that client. |
| `--client-host <host>` | The host that client uses for the server; default the host of `--server-addr`, or `127.0.0.1` with `--via`. |
| `--via "<command>"` | A tunnel to start from the operator's machine for that client, a whole command. |
| `--docker-network <name>`, `--docker-prefix <prefix>` | Network and container-name prefix for `docker:` clients. |
| `--with-state`, `--keep` | Collect the state directories; leave the server host's directory in place. |

The server-side scripts do not depend on the driver: they run directly on the
server host as before.

**A client on a machine that cannot reach the server** (the macOS laptop that
sits behind the operator's machine). The tunnel the driver starts is a reverse
one, opened from the operator's machine:

```sh
ssh -N -R 7443:<server-ip>:7443 -R 7444:<server-ip>:7444 -o ExitOnForwardFailure=yes user@mac
```

It makes `127.0.0.1:7443` on the laptop reach the server through the
operator's machine, so the client there connects to `127.0.0.1` and the
pinned TLS key is checked end to end: the tunnel carries bytes and cannot
read them. Forward the port after the listen port as well, which the
interceptor scenario uses. The operator's machine must reach `<server-ip>` and
the laptop's `sshd` (Remote Login on macOS must be on, and the laptop's
`sshd` must allow `AllowTcpForwarding`, which is the default). Build the tool
on the laptop with `cargo build --release -p vivac-team-acceptance` and pass
that directory as `--client-bin`. The round trips from that client include
both hops, so they say nothing about an office network.

## What the driver proves and does not prove

It proves that each scenario passes with its clients on the hosts you
described, which is the same check as the scripts make when run by hand.
Because every client's traffic to the server is its own TLS connection to the
pinned key, a client reached through a tunnel proves the pin holds across it.

It does not prove the network: a `docker:` client on the operator's machine
reaches the server through whatever route that machine has, and a tunnelled
one adds two hops. It does not check the host key of a machine it only sends a
tool to, beyond what your `ssh` options say. Its progress is polled every half
a second, so a client's lines reach the scenario up to that late. It leaves
the server host alone outside its own directory, and a run that is killed
before it can clean up, on a power cut or a closed laptop, leaves that
directory and its processes behind: the directory name carries the run's
start time.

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
check; its `signed` field counts the requests it signed, and `fork` says whether
it stopped because the server reported, at the revision a request was signed for,
a digest other than the one it signed. It does not rebuild or sign again then:
it logs a `fork` line, writes the reason to standard error and fails. The exit status is 0 passed, 1 failed, 2 wrong usage. The device seeds
are the public RFC 8032 test keys, so no fixture protects anything.
