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

</div>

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

<div align="center">

**[How to work with it](#how-to-work-with-it)** · **[What you get](#what-you-get)** · **[See it](#see-it)** · **[Install](#install)** · **[First five minutes](#the-first-five-minutes)** · **[Why one map](#one-map)** · **[Bring a project in](docs/MIGRATING.md)**

</div>

---

## How to work with it

**One tree per product. Every folder you work on it from is a lane.** The tree
holds what was decided and why. A lane holds where you are in that work: its
stack, its focus, its last stop. Two folders of one product share the history
and keep their own place in it.

### The loop

Set a folder up once:

```sh
vivac init                  # plants the tree, or joins the one above
vivac setup claude-code     # or codex, antigravity, opencode
```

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
something deferred (`park`), something finished (`pop`).
→ [When each one runs](docs/SEAMS.md)

### Norms

- **A norm hangs from the work it belongs to.** It is in force while that work
  is open, and it ends when the work closes. With `vivac scope work`, the brief
  carries the project's norms and those of the work on the focus line, and
  only counts the rest.
- **Hang a norm from the root** with `--root` when it holds for the whole
  product.
- **A norm about files names them with `--governs`.** Write the globs the way
  the repositories are named in the tree's own folder, for example
  `--governs "Web/src/**"`. The same norm reaches the agent from any lane,
  whatever that lane calls the folder.

### Where you work, and what to do

Every folder also needs `vivac setup` for its harness once. Claude Code, Codex
and Antigravity can instead be set up once for your user, with `--user`
([how](docs/SETUP.md#user-level-setup)).

| Your situation | What to run | What vivac does |
|---|---|---|
| **One folder, one repository** | `vivac init` there | The folder is the tree and its first lane |
| **Several branches in that folder** | nothing | The branch is recorded on each write. When it moves, the brief says so; the stack stays |
| **A product split across repositories in one parent folder** | `vivac init` in the parent folder | Every repository two levels down is declared, each by its root commit |
| **Another folder, under the tree's folder** | `vivac init` there | It becomes a lane of the tree above |
| **A folder somewhere else holding clones or worktrees of some of the repositories** | `vivac init --join <name or path>` there | A lane. Files in it are matched by the name their repository has in the tree's folder, found by root commit, whatever the lane calls the folder |
| **A folder that is a single repository** | `vivac init --join <name or path>` there | The same: the lane is the repository |
| **A folder with no repositories**, for notes, documents or infrastructure | `vivac init --join <name or path>` there | A lane. Files are matched by their path in it |
| **A repository cloned into a lane, or deleted from it** | nothing | The lane's repositories follow its folder at the end of each turn. A new one's norms arrive from then on |
| **An agent creates a worktree** from a session opened elsewhere | nothing | It is a site of the session's lane, not a lane. Its files get the norms of the repository it came from, the brief lists it, and `vivac reconcile` says what changed in it |
| **You open a session inside a worktree** | nothing | It becomes a lane of its own the first time something writes from it |
| **Two harnesses on one folder** | `vivac setup` once for each | Each harness gets its own files. The tree is still one |
| **Which lanes exist, and what each is on** | `vivac stack --lanes` | |
| **The tree should live in another folder** | `vivac relocate <destination>` | The folder it leaves becomes one of its lanes |
| **You finished the work in a lane** | tell the agent; it runs `vivac lane finish`, shows you the list, then `--yes <code>` | Its open work closes with the lane; the list first names any norm that stops reaching sessions with it. Then the folder can go. `vivac lane reopen` undoes it |
| **Several products** | `vivac init` in each | One tree each. `vivac find "<text>" --everywhere` searches them all, and `vivac web` shows them all |

What vivac does not do: it reads no paths out of shell commands, Antigravity
gets no file norms, and two trees for one product are never merged into one.

→ [Lanes in full](docs/LANES.md) · [Every command](docs/USAGE.md)

---

## Built for one person's own work

I run eight projects in parallel — open source, work and my own — and five
of them are large. Every time I came back to one I had to piece together what
had been decided in it, and more than once I watched the agent change
something we had already settled, because both of us had forgotten we had.
What I had against that was manual: ending each stretch of work by asking
the model for *a safepoint, so we can pick this up later*, or keeping a
`where_are_we.txt` at the root of the project.

vivac is what replaced them, and it is still measured on those projects. That
is the whole of its pedigree, and it shows in what got built: every mechanism
here came out of a defect that had already cost me days, and every number on
this page came off a real tree rather than a benchmark written to make a
README look good.

The tree this project keeps of itself, 23 days in: **695 nodes, 315 of them
closed, 176 standing decisions, 16 levels deep.**

Three of those defects, and what each one turned into:

- **A run marked `DONE` with its findings still open** — and 26 days before
  anybody noticed. Now `vivac done` refuses, and says what is missing.
- **A reading list of 109 open fronts across 224 lines**, with the one
  touched yesterday at the bottom. Now `open` answers *what is waiting on
  you*, in that order, and stops at ten.
- **Three claims shipped to crates.io that the binary beside them
  contradicted.** Now a test runs every command this page shows and holds its
  lists against `--help`.

What I would not give up now is no single feature. It is looking at the tree
of what was decided and why; picking a project back up with whichever model
is at hand and having it know what the last one settled; and knowing where
the work stands at any moment. In my experience that is worth more than
anything else here, and I hope it serves you as well.

Issues are open, and I want to hear where it fails you. Pull requests are not
open yet; [`CONTRIBUTING.md`](CONTRIBUTING.md) says why.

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

---

## What you get

**The agent starts oriented, and nobody has to ask it to.** A hook runs
`vivac session start` when a session opens, so the first thing in its context
is where you are, what has already been decided, and what not to touch:

```
$ vivac brief

vivac · project: demo · lane: main · 2026-09-21
------------------------------------------------------------

 GOAL g1     Ship the 2.0 API
  |
  |-- t2     Replace the cache adapter
  |     why: the session bug traces back to it
  |
  `-- t6     Migrate the callers   <== HERE
        why: the old adapter had a different signature

 STANDING DECISIONS
  d5     Retry policy: three tries, then fail loudly

 LAST VIVAC
  v5 · push · 2026-09-21 · bcdba21
         you were about to: Migrate the callers

------------------------------------------------------------
 143 tokens · depth 3 · 0 parked
```

**In tokens, that is the whole argument.** A project keeping its state in
three places was asked to pick up where it left off. A hand-written plan
answered in **9,252 tokens**. A memory system answered *“maybe”* in about
**12,720**, depending on which of two names for the project it resolved. The
tree answered in **100**. The brief carries a token budget because a context
window is the one resource every session spends.

**Nothing closes over what is still open.** The one operation in the model
that rejects, and it earns it: a run marked done over open findings took 26
days to be spotted once.

```
$ vivac done 2

  t2 CANNOT close: 1 open closure condition(s)

      t6     Migrate the callers

  A run closes with its findings, not with its report.
  Closing it anyway leaves a trace:  vivac done 2 --force
```

**Every decision keeps what it turned down**, and what it was judged against.
`--alternative` holds the option rejected, `--supersedes` links a reversal to
what it reverses, and `--against` records the rule or pillar that decided it —
so a decision can be argued with a year later instead of guessed at. This
project's own tree carries 176 of them.

**An assumption that falls does not take its children with it.** `abandon`
marks the premise refuted and everything under it goes with it, except what
you rescue — and what is rescued **still hangs where it was born**, because
being born somewhere is not undone by that place turning out to be wrong.

---

## What it does not promise

**It saves tokens, not all of them.** Picking a project up took the tree 100
tokens where a hand-written plan took 9,252, and that difference comes back
every time a session opens. The agent still reads files, still reasons and
still explains itself, and none of that gets cheaper.

**It does not make sure nothing is ever forgotten.** No memory system can,
this one included, because every one of them still runs on the model's
judgement: *should I save this? is this a finding? do I need to read the tree
again before I answer?* The best skill in the world, a hundred subagents or a
hundred daemons move where that judgement happens, and none of them removes
it. vivac hangs capture off the seams of the work rather than off that
judgement, and still [measures where it slips](docs/SEAMS.md#where-it-slipped-and-what-changed).

What is left over after that is why the tree is built to be looked at.

---

## See it

```sh
vivac web
```

The agent writes the tree, and you can read it at any moment without asking
the agent anything. `vivac web` opens every project on this machine in a
browser: which one moved and which has been sitting still, what changed in
one while you were away, a node's whole lineage, and the whole tree. Its Agents
page compares native versions across harnesses and applies an explicitly reviewed
synchronization plan through the same operations as `vivac agents sync`. It is
also where the Artifacts page connects retained deliveries to their producer
and decisions referencing exact revisions. Checks, capture and restore use
the artifact engine; downloads verify the selected revision before sending it
as an attachment. Static HTML, CSS and JavaScript bundles retain all declared
members as one revision and restore into a new directory. HTML revisions and
bundles can open in a restricted browser preview separate from the Vivac
session. See [Artifact custody](docs/ARTIFACTS.md). This
is where you see the state of each item for yourself, and where you catch what
the agent let pass.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/web-index-dark.png">
  <img alt="The index of vivac web with four example projects as cards. billing-api moved today, and its last stop made by hand was yesterday, with work since. field-app moved two days ago and nothing since its last stop. ci-costs moved yesterday, six days after its last stop. docs-site has not moved in thirteen days and has no stop made by hand. Each card names the node where its work was left." src="docs/img/web-index-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/web-today-dark.png">
  <img alt="The page of one example project, billing-api. What moved since the last stop you made: four nodes opened, among them a finding and a decision, and one closed with its outcome. Where you are: the goal, the task under it, and the task you are on, marked you are here. What governs this point: two standing decisions. Do not touch now: one parked node, with the words it was parked with." src="docs/img/web-today-light.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/web-tree-dark.png">
  <img alt="The map of the same project: all eleven nodes, each on a rail drawn from the node it was born from. The goal carries the cache adapter task, which carries a closed finding, the retry decision and the task of migrating the callers, with its own finding, decision and closed sub-task under it. The parked rate-limiting node hangs from the goal, and the security pillar stands as a second root with its rule under it. Closed nodes are hollow and struck out. A panel beside the map says how to read it." src="docs/img/web-tree-light.png">
</picture>

<sub>Four example projects, written by real vivac commands with
[`tools/web-screenshots.py`](tools/web-screenshots.py), which takes these
pictures again whenever the pages change.</sub>

A server you start and that dies when you close it, bound to `127.0.0.1`,
reachable through a one-time key it prints. It has no functions of its own:
anything a page needs is built on the command line first.
→ [**What the web is, and is not**](docs/USAGE.md#the-maintainer-looks)

---

## One map

**vivac was not built to compete with memory systems.** I have used
[engram](https://github.com/Gentleman-Programming/engram), by Alan Buscaglia,
and I contribute to it. What I set out to build was a record of decisions, and
the road there turned out to need a memory; that is how vivac came to work as
one, kept in a file in the project so that whichever harness or model you
open it with reads the same thing. It is not a better memory system than
engram or any other. It was built for something else.

That is why the advice runs both ways. **If you already use a memory system
and it serves you, do not add vivac. If you want vivac for the tree, do not
keep another one beside it** — any one. Each system injects its own context
into the model, and **two maps collide**: each points the agent at what it
holds, and sooner or later one settles something the other mapped
differently, with nobody noticing which of the two oriented the decision.

That is observed, not assumed:

- **A written rule can create a seat no tool can read.** In one project an
  instruction told the agent to mirror every update into its memory system.
  That made three seats at the table, and the one that actually governed was
  the only one nothing could inspect.
- **The harness brings its own map, whether you chose it or not.** In the
  project that builds vivac — with everything else deliberately turned off,
  precisely to test whether the tree alone could carry the thread — the
  harness's automatic memory kept injecting a copy of the project's doctrine
  into every session **for five days** before anybody noticed. The measurement
  was not wrong. It was invalid, and nothing said so.

### So why not just the harness?

It gives you the session. It does not give you three things, and each absence
is a specific failure rather than a missing feature:

- **No edge.** It stores what was learned, not which piece of work it came out
  of, so there is nothing to walk back along.
- **No focus.** Everything recalled is equally present, and none of it says
  *you are here* — or, more to the point, *do not touch that*.
- **No open and closed state.** Nothing can be reported as still missing.

And **the harness's memory belongs to the harness.** Change tool and the
thread does not come with you. `.vivac/` is a file in your project: plain JSON
lines, exportable in one command, readable without this binary.

vivac turns nothing off, and neither does setup — another system is not
vivac's to touch. What it gives you is a skill that finds every other map the
agent receives and offers to retire each one, after you say yes, in a form
that can be undone.

---

## What it costs

Budgets, not aspirations: a read is given **50 ms** and a write **5 ms**, and
where that is missed it is named rather than left out.

Measured on 18 September 2026 at **ten thousand nodes**, 200 calls per cell,
on two machines and at two tree shapes, because what `brief` and `open` cost
is governed by how many fronts are still open rather than by how many nodes
exist. p99 in milliseconds:

| | `brief` | `why` | `open` | `find` |
|---|---|---|---|---|
| **CLI**, cold process, Linux | 15.5 | 18.8 | 20.4 | 19.9 |
| **MCP**, resident server, Linux | 0.5 | 7.1 | 4.2 | 8.8 |

A write over MCP is **0.6 ms at p99** and flat in the size of the tree. And
because context is the budget that actually binds, the payloads are measured
too: `vivac_open` over ten thousand nodes went from 1,993,053 bytes to
**599,012**, and `why --json` on a deep node from 86,894 to **7,139**.

→ [**The full numbers**](docs/PERFORMANCE.md) — both machines, both tree
shapes, the write table, and what Windows misses and why.

---

## What it never stores

A provenance tree is a map of where a system is weak and not yet fixed, which
forces a few things that are not negotiable:

- **No keys and no secrets.** A redaction guard at write time. In doubt it
  refuses and says why; it never stores in silence.
- **No personal data.** No email, no name, no home path. The `actor` on every
  event is an opaque identifier.
- **No file contents in the provenance log.** Only paths, references and prose about what was
  decided — so a leak bounds to *what was being worked on*, never to *what the
  code is*.
- **No telemetry.** The binary does not phone home. Ever. Team mode, when it
  arrives, talks only to the server of an organization the person joined, and
  sends only what joining showed them.

These come from the [pillars](docs/PILLARS.md): **security vetoes, correctness
refuses cost as an argument, performance budgets, UX proves a surface is worth
reading, DX judges.**

---

## Install

Every [release](https://github.com/JAAvila-Of/vivac/releases) carries a
precompiled binary — Linux and macOS on `x86_64` and `aarch64`, Windows on
`x86_64` — listed in `SHA256SUMS` and carrying signed build provenance.
Use the [client provenance verification contract](docs/CLIENT-RELEASE-PROVENANCE.md)
to check its signed publisher identity and independently approved source commit
before unpacking it and putting `vivac` on your `PATH`.

With a Rust toolchain, 1.89 or newer, and a C compiler for bundled SQLite:

```sh
cargo install vivac
```

`cargo install` is not the fallback: it builds from the source published to
crates.io, so it stays the auditable path for anyone who cares about the
supply chain of a tool that reads their work.
SQLite is compiled into the binary; no system SQLite or Python installation is
required at runtime. Release archives include the compiled dependency.

To move to a newer release, run `vivac update`. It shows how this vivac was
installed and what replacing it takes — the `cargo install` that built it, or
the release archive it came from, checked against `SHA256SUMS` — and does it
once you answer yes. On Windows it sets the running copy aside first, so the
install does not wait for your sessions to close. Afterwards it offers, in one
question, to bring the setup on this machine up to date with the new version
(`vivac setup --refresh`). With no terminal to answer in, it only says what
to type.
→ [**Setting it up**](docs/SETUP.md)

---

## The first five minutes

**1.** In the folder you open your agent in. The first plants the tree, the
second gives your agent the hooks, the opening module, the server and the skills. Both show every
file they will touch, and the exact command each hook will run, and then ask:

```sh
vivac init
vivac setup claude-code
```

Use `vivac setup codex` for Codex, `vivac setup antigravity` for Antigravity
and `vivac setup opencode` for OpenCode. If the tree lives in a parent folder
and you open Claude Code, Codex or Antigravity in one of its repositories,
`vivac setup claude-code --user`, `vivac setup codex --user` or
`vivac setup antigravity --user` installs once in that harness's own
configuration folder instead, with no project files ([how](docs/SETUP.md#user-level-setup)). Setup also installs `vivac-artifacts` for
visual or interactive previews: self-contained HTML or a complete HTML/CSS/JS
frontend, preferably without a backend. Each captured revision needs a brief
description. A contained SQLite frontend also needs the installed
`sqlite_application` capability and a fixed JavaScript runtime supplied by vivac
and retained with the revision. Other file deliveries require the person's
explicit selection.
Setup does not capture files automatically. See
[Artifact custody](docs/ARTIFACTS.md).

**2.** Start the first thread. You were going to say what you are doing
anyway; saying it here is what creates the edge, for free:

```sh
vivac push "Replace the cache adapter" --why "the session bug traces back to it"
vivac push "No test for expiry" --why "no way to reproduce it" --blocks
vivac pop "reproduced: sessions expire at 300s, not 3600"
```

**3.** Ask where you are, and why:

```sh
vivac brief        where you are, and what NOT to touch
vivac why 2        the path from the root, narrated
vivac open         what is waiting on you, and what has been sitting
vivac web          the whole tree in a browser, on this machine only
```

That is the loop. → [**When each one runs**](docs/SEAMS.md), and what to say
when your agent skips one · [**Every command**](docs/USAGE.md)

**Check the first handoff before relying on it.** Start a fresh session without
the previous conversation. Read `vivac brief` for the focus and saved next step.
Ask the agent to show what is finished, what comes next,
why a decision was made and which alternative was rejected, what must not
change, and what was deferred. Have it cite the tree; if an answer exists only
in the old conversation, capture it before continuing. Passing application
tests and generating setup files do not prove that this knowledge was recorded.
Codex still needs the [trust and hook approvals](docs/SETUP.md#codex) described
by setup; generated configuration alone does not prove the agent received it.

Try a [backup and recovery drill](docs/BACKUP.md) in a disposable project too.
Verification can run while the source is healthy; recovery requires retiring
the original authority and a new destination. Repository contents and harness
settings need separate recovery; the tree's recovery copy does not include them.

---

## Bringing a project in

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
writing anything, checks what it wrote — and then offers to retire the other
maps, one at a time. **That last step is the point, not the tidying up:** a
full tree with the old records still talking to the agent is
[two maps](#one-map), which is the state this gets you out of.

→ [**Bringing a project in**](docs/MIGRATING.md), and [**what happened on real
projects**](docs/MIGRATING.md#what-happened-on-real-projects): eight migrations,
two measured source by source, and what each failure changed.

---

## Lanes

You work on one product from more than one folder: a checkout on `main`, a
second one for a hotfix, a third for reviewing somebody else's branch. Or one
folder and ten branch changes a day.

**The record must not fork when the folders do.** *What was this born from?*
has one answer for the product, not one per checkout — three trees answering
it three ways is three wrong answers.

So the tree belongs to the **product**, and every folder that works on it is a
**lane**. The branch is a fact recorded on each write, not something the tree
is kept in.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/lanes-dark.svg">
  <img alt="Three folders of the same product, each on a different branch, each marked as a lane, all writing into one .vivac tree. Every write carries the folder and the branch it came from." src="docs/img/lanes-light.svg">
</picture>

What that buys you: the brief tells you when a branch moved under you, and
what the other lanes have done since you last wrote here.

Which command fits which folder is in
[How to work with it](#where-you-work-and-what-to-do).

→ [**`docs/LANES.md`**](docs/LANES.md) — what a lane is and is not, and the
four ways to get it wrong.

---

## Where this is measured

The integrations preserve native tools, messaging and delegation. Vivac withholds
its own invalid or incomplete context and reports unverified openings without
stopping native work. Preparing a snapshot does not guarantee that a resumed
subagent receives it; see the [delivery contract](docs/INSTRUCTION-DELIVERY.md).

| | |
|---|---|
| **Claude Code** | `vivac setup claude-code` writes the opening module, the hooks, the server and the skill. This is the harness used for the measurements on this page; those measurements do not benchmark the new opening module. See [instruction delivery](docs/INSTRUCTION-DELIVERY.md) for its separate native checks. |
| **Codex** | `vivac setup codex` leaves a project just as ready, where Codex reads it. A real Codex session was walked end to end on 22 September 2026: the server resolves once the project is trusted, the skill is offered to the model, the opening hook puts the brief into the agent's context, and the closing hook leaves its stop. It merges with what is already there, runs twice without writing anything the second time, and takes itself back — the same way the Claude Code side does, and through the same three flags. The tree is neither side's: `vivac init` plants it once, and both harnesses read the one it left. |
| **Antigravity** | `vivac setup antigravity` writes the server, the hooks and the skills into `.agents/`, which its CLI, app and IDE all read. A real CLI session was walked end to end on 3 December 2026: the opening puts the brief into a new conversation, a second conversation in the same folder is told about the first and the first is told about the second, a command the agent runs answers for the conversation's folder, the server answers, and the closing hook leaves its stop. Antigravity has no event for resuming or compacting a conversation, so vivac notices both itself, from the process the turn runs under and from the conversation's transcript, and hands the brief over again: see [how](docs/SETUP.md#antigravity). |
| **OpenCode** | `vivac setup opencode` writes a plugin into `.opencode/plugins/`, the server into `opencode.json` and the skills into `.agents/`. The plugin only carries data between OpenCode and the vivac binary, which keeps every rule. A real `opencode run` session was walked end to end on 3 December 2026: the brief reaches every model call, after resuming the session in a new process and after compacting it too, a command the agent runs answers for the session's folder, the server answers, two sessions in the same folder are each told about the other, a subagent opens no session of its own, and the end of every turn reaches vivac. The interactive TUI loads the same plugins but has not been walked. |
| **Anything else** | The hooks call ordinary commands. Any harness that can run one when a session opens and put its output in the agent's context can call the same one, and any MCP client can run `vivac mcp`. Its name in the MCP Registry is `mcp-name: io.github.JAAvila-Of/vivac`. |

One step of that walk is not measured and cannot be: approving each hook
inside Codex is something a person does, once, and looking at a person is not
a measurement.

Not there yet: team mode. The project is in `0.x` and
[**breaks on the minor**](docs/VERSIONING.md) while it is.

---

## Documentation

| | |
|---|---|
| [**When each command runs**](docs/SEAMS.md) | the moments of a session, who acts at each, and what to say if the agent skips one |
| [**Using it**](docs/USAGE.md) | every command, grouped by who runs it |
| [**Setting it up**](docs/SETUP.md) | what setup writes, Codex, Antigravity, OpenCode, the MCP server, where things are stored |
| [**Agent custody**](docs/AGENT-CUSTODY.md) | inventory, guided sync, web comparisons and explicit model assignments |
| [**Bringing a project in**](docs/MIGRATING.md) | the migration, and why it is a migration and not an addition |
| [**Lanes**](docs/LANES.md) | one product, several folders, one tree |
| [**What it costs**](docs/PERFORMANCE.md) | the full measurements, and how they were taken |
| [**Versioning**](docs/VERSIONING.md) | what breaks when, and what keeps `1.0` away |
| [**Where it sits**](docs/POSITION.md) | what each category of tool stores, and where each is better than this |
| [**Pillars**](docs/PILLARS.md) | the five arbiters every decision here is judged against |
| [**Artifact custody**](docs/ARTIFACTS.md) | retain selected files and complete frontend bundles, including supported SQLite applications; reference and recover exact revisions |

## Licence

`MIT OR Apache-2.0`, at the option of whoever uses it. The text of each is in
[`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE).

The licence covers the code and not the name: a fork is free, and it goes out
under a name of its own. [`TRADEMARKS.md`](TRADEMARKS.md) says what the name
and the logo can be used for. A security flaw goes privately, as
[`SECURITY.md`](SECURITY.md) says.
