<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/logo-dark.svg">
    <img alt="vivac™" src="docs/img/logo-light.svg" width="320">
  </picture>
</h1>

**A tree where every node knows which node it was born from.**

*So that months later something can still answer “why are we here?”*

[![ci](https://github.com/JAAvila-Of/vivac/actions/workflows/ci.yml/badge.svg)](https://github.com/JAAvila-Of/vivac/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/vivac?color=2f5d50&labelColor=24292f)](https://crates.io/crates/vivac)
[![msrv](https://img.shields.io/badge/msrv-1.89-2f5d50?labelColor=24292f)](rust-toolchain.toml)
[![licence](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-24292f)](#licence)

**[Install](#install)** · **[Getting started](#getting-started)** · **[The problem](#the-problem)** · **[One map](#one-map)** · **[What it costs](#what-it-costs)** · **[Documentation](#documentation)**

</div>

---

## Install

vivac is one binary, with nothing else to install beside it. Every
[release](https://github.com/JAAvila-Of/vivac/releases) carries it for Linux
and macOS on `x86_64` and `aarch64` and for Windows on `x86_64`, listed in
`SHA256SUMS`. Open the steps for your system:

<details>
<summary><b>Linux</b> · x86_64 or aarch64</summary>

```sh
target=x86_64-unknown-linux-musl   # aarch64-unknown-linux-musl on ARM
url=https://github.com/JAAvila-Of/vivac/releases/latest/download
curl -fsSL -O "$url/vivac-$target.tar.gz" -O "$url/SHA256SUMS"
grep " vivac-$target.tar.gz\$" SHA256SUMS | sha256sum -c
tar xzf "vivac-$target.tar.gz"
mkdir -p ~/.local/bin && cp "vivac-$target/vivac" ~/.local/bin/
```

The binary is statically linked, so it runs on any distribution. If
`~/.local/bin` is not on your `PATH`, add it, then check with
`vivac --version`.

</details>

<details>
<summary><b>macOS</b> · Apple silicon or Intel</summary>

```sh
target=aarch64-apple-darwin   # x86_64-apple-darwin on Intel
url=https://github.com/JAAvila-Of/vivac/releases/latest/download
curl -fsSL -O "$url/vivac-$target.tar.gz" -O "$url/SHA256SUMS"
grep " vivac-$target.tar.gz\$" SHA256SUMS | shasum -a 256 -c
tar xzf "vivac-$target.tar.gz"
mkdir -p ~/.local/bin && cp "vivac-$target/vivac" ~/.local/bin/
```

If `~/.local/bin` is not on your `PATH`, add it, then check with
`vivac --version`.

</details>

<details>
<summary><b>Windows</b> · x86_64</summary>

vivac is a command-line program. Double-clicking `vivac.exe` opens a window
that closes at once; run it from PowerShell or another terminal instead.

Download `vivac-x86_64-pc-windows-msvc.zip` and `SHA256SUMS` from the
[latest release](https://github.com/JAAvila-Of/vivac/releases/latest), then,
in the folder that holds both:

```powershell
$zip = "vivac-x86_64-pc-windows-msvc.zip"
$want = ((Select-String -SimpleMatch $zip SHA256SUMS).Line -split "\s+")[0]
if ((Get-FileHash $zip).Hash -ne $want) { throw "checksum mismatch" }
$dir = "$env:LOCALAPPDATA\Programs\vivac"
Expand-Archive $zip $env:TEMP\vivac -Force
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item $env:TEMP\vivac\vivac-x86_64-pc-windows-msvc\vivac.exe $dir
$path = [Environment]::GetEnvironmentVariable("Path", "User")
[Environment]::SetEnvironmentVariable("Path", "$path;$dir", "User")
```

Open a new terminal and check it with `vivac --version`. The binary needs
nothing else installed, not even the Visual C++ runtime.

</details>

<details>
<summary><b>With cargo</b> · any of them</summary>

With Rust 1.89 or newer, and a C compiler for the SQLite compiled into the
binary:

```sh
cargo install vivac
```

It builds from the source published to crates.io, so it is the auditable path
for anyone who cares about the supply chain of a tool that reads their work.

On Windows, Rust links with Microsoft's linker, so it needs the Build Tools
for Visual Studio with the C++ workload, which also compile SQLite. Without
them the build stops with "linker `link.exe` not found". To install them, then
open a new terminal and run `cargo install vivac`:

```powershell
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

</details>

Every archive also carries signed build provenance, which you can
[check before unpacking it](docs/CLIENT-RELEASE-PROVENANCE.md).

**To update**, run `vivac update`. It says how this copy was installed and
what replacing it takes, does it once you answer yes, and then offers to bring
the setup on this machine up to the new version.

---

## Getting started

**One tree per product. Every folder you work on it from is a lane.** The tree
holds what was decided and why. A lane holds where you are in that work: its
stack, its focus, its last stop. Two folders of one product share the history
and keep their own place in it.

Two commands do the setting up. `vivac setup` connects your harness, and
`vivac init` decides which tree a folder belongs to. Both show every file they
will touch, and the exact command each hook will run, and then ask.

### First, connect your harness

Once per machine, for you:

```sh
vivac setup claude-code --user     # or codex, antigravity, opencode
```

It installs vivac in that harness's own configuration folder, so every folder
you open the agent in is covered, and nothing goes into your repositories.
Codex runs a hook only after you approve it: open it and use `/hooks` once.
Antigravity's app and IDE ask before vivac's tools run: answer "Yes, and
always allow".

When the configuration should travel with the code instead, so a teammate who
clones it gets the same hooks, run `vivac setup claude-code` in the project
after `vivac init`. Use one or the other for a tree, not both: with both, the
agent sees vivac's tools twice.
[Which to choose](docs/SETUP.md#project-setup-or-user-setup) ·
[what each writes](docs/SETUP.md)

### Start a project

| Your situation | What to run |
|---|---|
| **A product in one repository** | `vivac init` in it. The folder is the tree's first lane |
| **A product split across repositories in one parent folder** | `vivac init` in the parent folder. It declares every repository two levels down, and opening the agent in the parent or in any repository below it is the same lane |
| **A product that already keeps what it has learned**, in a memory system, `CLAUDE.md`, `AGENTS.md` or documents | `vivac init`, then [bring it in](#bringing-a-project-in) |
| **Several products** | `vivac init` in each. `vivac find "<text>" --everywhere` searches them all |

### Work in it

After that, most of the work happens through the hooks, without you asking:

| When | What vivac does |
|---|---|
| a session opens | hands the agent the brief: the focus, the norms in force, what not to touch |
| every message | brings the norms of the nodes the message names |
| before a file is read or edited | brings the norms whose `--governs` covers that file |
| every write to the tree | records the branch and commit each repository of the lane is on |
| the end of a turn | leaves a stop if the tree changed, and keeps the lane's repositories equal to what its folder holds |

The agent writes at the seams of the work: a new line of work (`push`), a
settled choice (`decide`), a norm (`add --type constraint`), a finding,
something deferred (`park`), something finished (`pop`). You were going to
say what you are doing anyway; saying it here is what creates the edge:

```sh
vivac push "Replace the cache adapter" --why "the session bug traces back to it"
vivac push "No test for expiry" --why "no way to reproduce it" --blocks
vivac pop "reproduced: sessions expire at 300s, not 3600"
```

A norm hangs from the work it belongs to and ends when that work closes;
`--root` makes it hold for the whole product, and `--governs "Web/src/**"`
ties it to files, named the way the repositories are named in the tree's own
folder.

### The loop

Four reads answer where you are, and why:

```sh
vivac brief        where you are, and what NOT to touch
vivac why 2        the path from the root, narrated
vivac open         what is waiting on you, and what has been sitting
vivac web          the whole tree in a browser, on this machine only
```

`vivac web` opens every project on this machine: which one moved, what changed
while you were away, a node's whole lineage, and the whole tree. It is where
you see the state of each item for yourself, and catch what the agent let
pass. It also compares agent configurations across harnesses
([agent custody](docs/AGENT-CUSTODY.md)) and keeps delivered files beside the
work that produced them ([artifact custody](docs/ARTIFACTS.md)).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/web-tree-dark.png">
  <img alt="The map of an example project, billing-api: all eleven nodes, each on a rail drawn from the node it was born from. The goal carries the cache adapter task, which carries a closed finding, the retry decision and the task of migrating the callers, with its own finding, decision and closed sub-task under it. The parked rate-limiting node hangs from the goal, and the security pillar stands as a second root with its rule under it. Closed nodes are hollow and struck out. A panel beside the map says how to read it." src="docs/img/web-tree-light.png">
</picture>

<details>
<summary>Two more pages of <code>vivac web</code></summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/web-index-dark.png">
  <img alt="The index of vivac web with four example projects as cards. billing-api moved today, and its last stop made by hand was yesterday, with work since. field-app moved two days ago and nothing since its last stop. ci-costs moved yesterday, six days after its last stop. docs-site has not moved in thirteen days and has no stop made by hand. Each card names the node where its work was left." src="docs/img/web-index-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/web-today-dark.png">
  <img alt="The page of one example project, billing-api. What moved since the last stop you made: four nodes opened, among them a finding and a decision, and one closed with its outcome. Where you are: the goal, the task under it, and the task you are on, marked you are here. What governs this point: two standing decisions. Do not touch now: one parked node, with the words it was parked with." src="docs/img/web-today-light.png">
</picture>

<sub>Example projects, written by real vivac commands with
[`tools/web-screenshots.py`](tools/web-screenshots.py), which takes these
pictures again whenever the pages change.</sub>

</details>

The web is a server you start, bound to `127.0.0.1`, reachable through a
one-time key it prints, and gone when you close it. It has no functions of its
own: anything a page needs is built on the command line first.
→ [**When each command runs**](docs/SEAMS.md), and what to say when your agent
skips one · [**Every command**](docs/USAGE.md)

### More folders, branches and worktrees

<details>
<summary>Every other layout, and what vivac does with it</summary>

| Your situation | What to run | What vivac does |
|---|---|---|
| **Another folder, under the tree's folder** | `vivac init` there | It becomes a lane of the tree above |
| **A folder somewhere else holding clones of the product's repositories, or one that is a clone** | nothing, or `vivac init --join <name or path>` there | With the user setup, the first session of the day offers to join it, and the agent runs the `--join` once you say yes. Files in it are matched by the name their repository has in the tree's folder, found by root commit |
| **A folder with no repositories**, for notes, documents or infrastructure | `vivac init --join <name or path>` there | A lane. Files are matched by their path in it |
| **Several branches in one folder** | nothing | The branch is recorded on each write. When it moves, the brief says so; the stack stays |
| **A repository cloned into a lane, or deleted from it** | nothing | The lane's repositories follow its folder at the end of each turn |
| **You open a session inside a worktree** | nothing | It becomes a lane of its own the first time something writes from it |
| **An agent creates a worktree** from a session opened elsewhere | nothing | It is a site of the session's lane, not a lane. Its files get the norms of the repository it came from, and `vivac reconcile` says what changed in it |
| **The tree should live in another folder** | `vivac relocate <destination>` | The folder it leaves becomes one of its lanes |
| **Which lanes exist, and what each is on** | `vivac stack --lanes` | |

The record does not fork when the folders do: *what was this born from?* has
one answer for the product, not one per checkout. vivac reads no paths out of
shell commands, Antigravity gets no file norms, and two trees for one product
are never merged into one. → [Lanes in full](docs/LANES.md)

</details>

### Finish a lane

When the work in a folder is done, tell the agent. It runs
`vivac lane finish`, shows you the list — its open work, any norm that stops
reaching sessions with it, and what deleting the folder would lose, in git and
outside it — and closes it once you give it the code. Work that outlives the
folder stays open with `--keep <id>`, and `vivac lane reopen` undoes it. The
brief counts lanes quiet for 30 days, and `vivac lane review` says for each
whether it is ready to finish or what holds it.

### Bringing a project in

> **Nothing moves into vivac on its own.**

If your project already keeps what it has learned — in a memory system, in
`CLAUDE.md`, `AGENTS.md`, `MEMORY.md`, the harness's own memory, or internal
documents — **none of that is in the tree after `vivac setup`.** vivac never
reads another system and never reads those files, because telling a rule from
the prose around it takes judgment, and a tool that guessed would fill your
tree with confident nonsense on day one.

So it is a job for the agent, with you deciding what goes in. setup installs
the `vivac-migrate` skill, and you say:

> Use the vivac-migrate skill to bring everything this project knows into
> vivac.

It lists every source it finds, asks which to bring in, shows a plan before
writing anything, checks what it wrote, and then offers to retire the other
maps, one at a time. That last step is the point: a full tree with the old
records still talking to the agent is [two maps](#one-map).
→ [**Bringing a project in**](docs/MIGRATING.md), and what happened on eight
real migrations

---

## The problem

When you develop with an agentic AI, work spawns more work. Three hops in, you
have lost the thread of what you originally set out to do.

It is not a memory problem: usually everything is written down. **It is a
provenance problem.** What is written does not say what it was born *from*,
and without that edge there is no way to reconstruct why you are where you
are.

> Measured on a real compiler: the path between the goal and the day's work
> was **six levels deep**, spread across a chronologically ordered 8,853-line
> tracker, 52 planning documents and 21 issues. The structure was temporal,
> which is exactly the opposite of provenance.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/edge-dark.svg">
  <img alt="Left: five records in the order they were written, with nothing connecting them — everything is here, nothing says what came from what. Right: the same five records as a tree, each one pointing at the node it was born from, so walking up the edge reads as why you are here." src="docs/img/edge-light.svg">
</picture>

Logbooks, decision records, issue trackers and session memory for agents all
store the **node**. Where one of them stores the **edge** as well, it is a link
somebody has to remember to add — so it is missing on exactly the node where
nobody thought it would matter. [Where it sits](docs/POSITION.md) goes through
them category by category, and says where each one is better than this.

### What you get

```
$ vivac why 4

  Why we are here  ->  t4
  ------------------------------------------------------------------

  g1    Ship the 2.0 API
        the first customer is waiting on it
        (4 open / 1 closed below)
        |
        v
  t2    Replace the cache adapter
        the session bug traces back to it
        (3 open / 1 closed below)
        |
        v
  t4    No test for expiry  [closed]
        no way to reproduce the session bug
        ! the corpus run is what settled it
        = reproduced: sessions expire at 300s, not 3600

        ^^^ you are here

  In parallel, still open (3):
      t3     Rate limiting is undecided
      d5     Retry policy: three tries, then fail loudly
      t6     Migrate the callers

  t2 does not close until these close (1):
      t6     Migrate the callers
```

**The agent starts oriented, and nobody has to ask it to.** A hook hands it
the brief when a session opens: where you are, what has already been decided,
and what not to touch. A project keeping its state in three places was asked
to pick up where it left off: a hand-written plan answered in **9,252
tokens**, a memory system answered *“maybe”* in about **12,720**, and the tree
answered in **100**.

**Nothing closes over what is still open.** `vivac done` refuses while
something the node waits on is still open, and says what: a run marked done
over open findings once took 26 days to be spotted.

**Every decision keeps what it turned down**, and what it was judged against,
so it can be argued with a year later instead of guessed at. **An assumption
that falls does not take its children with it**: what you rescue still hangs
where it was born.

### Built for one person's own work

I run eight projects in parallel — open source, work and my own — and five
of them are large. Every time I came back to one I had to piece together what
had been decided in it, and more than once I watched the agent change
something we had already settled, because both of us had forgotten we had.
What I had against that was manual: asking the model for *a safepoint, so we
can pick this up later*, or keeping a `where_are_we.txt` at the root of the
project.

vivac is what replaced them, and it is still measured on those projects. Every
mechanism here came out of a defect that had already cost me days, and every
number on this page came off a real tree rather than a benchmark written to
make a README look good. What I would not give up now is looking at the tree
of what was decided and why, picking a project back up with whichever model
is at hand and having it know what the last one settled, and knowing where the
work stands at any moment.

It does not promise everything. **It saves tokens, not all of them:** the
agent still reads files, reasons and explains itself. **It does not make sure
nothing is ever forgotten:** no memory system can, because each still runs on
the model's judgement of what to save. vivac hangs capture off the seams of
the work rather than off that judgement, and
[measures where it slips](docs/SEAMS.md#where-it-slipped-and-what-changed);
what is left is why the tree is built to be looked at.

Issues are open, and I want to hear where it fails you. Pull requests are not
open yet; [`CONTRIBUTING.md`](CONTRIBUTING.md) says why.

## One map

**vivac was not built to compete with memory systems.** I have used
[engram](https://github.com/Gentleman-Programming/engram), by Alan Buscaglia,
and I contribute to it. What I set out to build was a record of decisions, and
the road there turned out to need a memory; that is how vivac came to work as
one, kept in a file in the project so that whichever harness or model you
open it with reads the same thing.

That is why the advice runs both ways. **If you already use a memory system
and it serves you, do not add vivac. If you want vivac for the tree, do not
keep another one beside it** — any one. Each system injects its own context
into the model, and **two maps collide**: each points the agent at what it
holds, and sooner or later one settles something the other mapped
differently, with nobody noticing which of the two oriented the decision. In
the project that builds vivac, with everything else turned off to test
whether the tree alone could carry the thread, the harness's automatic memory
kept injecting a copy of the project's doctrine into every session **for five
days** before anybody noticed.

The harness's own memory is not enough either. It stores what was learned,
not which piece of work it came out of; none of it says *you are here* or *do
not touch that*; nothing in it is open or closed; and it belongs to the
harness, so it stays behind when you change tool. `.vivac/` is a file in your
project: plain JSON lines, exportable in one command, readable without this
binary.

vivac turns nothing off, and neither does setup. The `vivac-migrate` skill
finds every other map the agent receives and offers to retire each one, after
you say yes, in a form that can be undone.

## What it costs

Budgets, not aspirations: a read is given **50 ms** and a write **5 ms**, and
where that is missed it is named rather than left out. Measured on 18
September 2026 at **ten thousand nodes**, p99 in milliseconds:

| | `brief` | `why` | `open` | `find` |
|---|---|---|---|---|
| **CLI**, cold process, Linux | 15.5 | 18.8 | 20.4 | 19.9 |
| **MCP**, resident server, Linux | 0.5 | 7.1 | 4.2 | 8.8 |

A write over MCP is **0.6 ms at p99** and flat in the size of the tree.
→ [**The full numbers**](docs/PERFORMANCE.md): both machines, both tree
shapes, the payload sizes, and what Windows misses and why.

### What it never stores

A provenance tree is a map of where a system is weak and not yet fixed, which
forces a few things that are not negotiable:

- **No keys and no secrets.** A redaction guard at write time. In doubt it
  refuses and says why; it never stores in silence. It also refuses the
  secret values an agent read from a configuration file.
- **No personal data.** No email, no name, no home path. The `actor` on every
  event is an opaque identifier.
- **No file contents in the provenance log.** Only paths, references and prose
  about what was decided — so a leak bounds to *what was being worked on*,
  never to *what the code is*.
- **No telemetry.** The binary does not phone home. Ever. Team mode, when it
  arrives, talks only to the server of an organization the person joined, and
  sends only what joining showed them.

These come from the [pillars](docs/PILLARS.md): **security vetoes, correctness
refuses cost as an argument, performance budgets, UX proves a surface is worth
reading, DX judges.**

## Where this is measured

| | |
|---|---|
| **Claude Code** | The harness behind the measurements on this page. They do not benchmark its opening module, which has [checks of its own](docs/INSTRUCTION-DELIVERY.md). |
| **Codex** | Walked end to end in a real session on 22 September 2026, from the opening brief to the closing stop. Approving its hooks is a person's step and is not measured. [How](docs/SETUP.md#codex) |
| **Antigravity** | Walked end to end in a real CLI session on 3 December 2026, and in the app on 16 December 2026 with two trees served by one user-level server. It has no event for resuming or compacting a conversation, so vivac notices both itself and hands the brief over again. [How](docs/SETUP.md#antigravity) |
| **OpenCode** | Walked end to end with `opencode run` on 3 December 2026, through resuming and compacting a session. The interactive TUI loads the same plugins but has not been walked. [How](docs/SETUP.md#opencode) |
| **Anything else** | The hooks call ordinary commands. Any harness that can run one when a session opens and put its output in the agent's context can call the same one, and any MCP client can run `vivac mcp`. Its name in the MCP Registry is `mcp-name: io.github.JAAvila-Of/vivac`. |

Every integration keeps the harness's native tools, messaging and delegation.
vivac withholds its own context when it is invalid or incomplete, and reports
an unverified opening without stopping native work
([delivery contract](docs/INSTRUCTION-DELIVERY.md)).

Not there yet: team mode, which builds only with `--features team` until it
is. The project is in `0.x` and
[**breaks on the minor**](docs/VERSIONING.md) while it is.

## Documentation

| | |
|---|---|
| [**When each command runs**](docs/SEAMS.md) | the moments of a session, who acts at each, and what to say if the agent skips one |
| [**Using it**](docs/USAGE.md) | every command, grouped by who runs it |
| [**Setting it up**](docs/SETUP.md) | what setup writes, project or user setup, Codex, Antigravity, OpenCode, the MCP server, where things are stored |
| [**Lanes**](docs/LANES.md) | one product, several folders, one tree |
| [**Bringing a project in**](docs/MIGRATING.md) | the migration, and why it is a migration and not an addition |
| [**Backup and recovery**](docs/BACKUP.md) | a verified copy of a tree, and a drill to run in a disposable project before you need it |
| [**Agent custody**](docs/AGENT-CUSTODY.md) | inventory, guided sync, web comparisons and explicit model assignments |
| [**Artifact custody**](docs/ARTIFACTS.md) | retain selected files and complete frontend bundles, including supported SQLite applications; reference and recover exact revisions |
| [**What it costs**](docs/PERFORMANCE.md) | the full measurements, and how they were taken |
| [**Versioning**](docs/VERSIONING.md) | what breaks when, and what keeps `1.0` away |
| [**Where it sits**](docs/POSITION.md) | what each category of tool stores, and where each is better than this |
| [**Pillars**](docs/PILLARS.md) | the five arbiters every decision here is judged against |

## Licence

`MIT OR Apache-2.0`, at the option of whoever uses it. The text of each is in
[`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE).

The licence covers the code and not the name: a fork is free, and it goes out
under a name of its own. [`TRADEMARKS.md`](TRADEMARKS.md) says what the name
and the logo can be used for. A security flaw goes privately, as
[`SECURITY.md`](SECURITY.md) says.
