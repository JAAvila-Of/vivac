# Setting it up

Two commands, because a project ready to work in answers two questions:
which tree this folder belongs to, and what your agent reads inside it.

```sh
vivac init
vivac setup claude-code
```

Run both in the folder you open your agent in. `init` plants the tree, or
joins the one this project already has, and declares this folder's own
thread in it. `setup` writes the hooks that hand the agent its brief, the
server it calls the tree through, and the skill it follows to bring in what
the project already knows.

**It used to be one command, and the second one is the price of a real
fix.** The tree was setup's to plant, so which harness you happened to name
decided things that have nothing to do with a harness: where the tree
lives, which folder becomes a lane, what the product is called. And `vivac
init` planted as well — a different tree, with no lane declared and no
version lock — so whether the guard that stops you keeping two maps of one
product ever fired depended on which of the two commands you had used, and
nothing told you. One road to plant is what removes that, and one road is
what costs the second command.

`setup` refuses now rather than planting half a project. It names the
`init` to run and writes nothing until you have run it.

## Checking before planting

Before creating a tree, `init` checks for nearby nested trees and projects in
the local registry. It also follows plain local filesystem paths declared in
`remote.origin.url` by repositories with an ordinary `.git` directory found
in this folder. It checks each source and at most two parent directories,
stopping at the first tree or lane marker. Readable trees' last repository
declarations supply the root commit comparison. It does not enumerate siblings, rebuild
the registry, follow chains of origins or execute Git inside a source tree.
Git parses captured configuration with includes disabled; remote URLs, remote
helpers, file URLs, UNC paths and device paths are not followed.
Links in an origin path are not followed and do not establish ownership.

A matching tree stops planting even with `--yes` or `--dry-run`. Use
`vivac init --join <path to the existing tree>` to retain its history. If that
tree should live here, move it with `vivac relocate` first. A deliberate fork
can use `vivac init --new-tree`; that choice does not override the refusal for
a tree nested inside this folder. Existing linked worktrees keep their normal
resolution through their main checkout; this check does not read that
checkout's origin or follow another chain from it.

Both registry and local-origin candidates have their configuration checked
before their logs. A closed tree (`share off`) or one without configuration
is excluded from automatic discovery without reading its log. The local walk
also stops there, so it cannot reach a different tree above that boundary.
No configuration is regenerated and no sharing setting is changed.

Local-origin discovery inspects at most 64 repositories and 64 source
candidates. Each Git or tree configuration and the Git parser's decoded
output are limited to 64 KiB. Readable local-source logs share a 64 MiB budget,
with the existing 512 KiB line and 1,024 JSON item limits. Registry matches
only need their first complete event, limited to 512 KiB, after the permission
check.

Unreadable or invalid registry candidates are omitted. A local tree that
cannot be checked because of invalid configuration, linked or unreadable
metadata, an incomplete readable log or an exceeded bound refuses the check
instead of accepting a partial result. Event and lane metadata behind a
closed or missing configuration is not inspected. Candidates and the registry
are not changed, including during `--dry-run`; absolute source paths and
configuration values are not printed.

A remote URL cannot reveal another clone's local path. With no registry match
or usable local reference, `init` retains its existing uncertainty warning;
an empty registry still allows the first product to be created. This check
does not prove global uniqueness.

Scripts that previously created another tree from a locally referenced source
may now be refused. Select `--join` or `--new-tree` explicitly before retrying;
`--yes` confirms the plan's writes and does not select a separate product.
Because a previously successful scripted `init` can now be refused, this
change requires a minor release under the [versioning policy](VERSIONING.md).
It does not change the event format.

---

## What it writes, and where

Claude Code reads its settings and its MCP servers only from the folder it was
opened in, not from the folders above, so that is where setup writes them. The
tree is the `.vivac/` it finds going up from there, and `init` is what put it
there. If you open the agent in more than one folder of the same project, run
both commands in each: `init` makes that folder a thread of the same tree, and
setup gives it the hooks and the server. The plan names every folder before
anything is written.

| File | What it gets |
|---|---|
| `.claude/settings.json` | `SessionStart` and `SubagentStart` run `vivac session start --hook --context claude-fallback`, which delivers the opening only when the module did not; `UserPromptSubmit` runs `vivac session guard --hook` to report an unverified opening receipt without blocking work, then `vivac session prompt --hook` for custody, capture reminders and the norms of work your message names; `PreToolUse` on `Read`, `Write`, `Edit`, `MultiEdit`, `NotebookEdit`, `Grep`, `Bash` and `PowerShell` runs `vivac session tool --hook` for the norms of the file and the [secrets the agent read](USAGE.md#secrets-the-agent-read); `Stop` runs `vivac session end --hook`; `SessionEnd` runs `vivac session ended --hook`, so the lane stops counting a session as soon as Claude Code closes it |
| `.claude/skills/vivac-opening/` | the experimental opening module: `.claude-plugin/plugin.json`, `hooks/hooks.json`, `hooks/register.mjs`, and an ownership receipt, `.vivac-owned.json` |
| `.mcp.json` | the server, which runs `vivac mcp` |
| `.claude/skills/vivac-migrate/` | the skill an agent follows to bring another record into the tree — see [Migrating](MIGRATING.md) |
| `.claude/skills/vivac-agents/` | selected agent transfers and synchronization — see [Agent custody](AGENT-CUSTODY.md) |
| `.claude/skills/vivac-artifacts/` | selected existing deliveries and reviewed revisions — see [Artifact custody](ARTIFACTS.md); setup does not capture files |

Everything goes into the project and nowhere else. `.vivac/` is not on the
list: the tree is `vivac init`'s, and setup neither writes it nor removes
it.

### It asks first, and it can be taken back

Before writing, setup shows every file it will create or add to, and the exact
command each hook and the server will run, and then it asks. `--dry-run` shows
the same and writes nothing. `--yes` writes without asking, for a script, or
for an agent that has already shown you the dry run.

setup adds to a file rather than replacing it, and keeps every key it does not
own in its place. It refuses a file it cannot parse, and an entry under its
name that it did not write. A second run finds nothing to do.

**It keeps no copy of the files it changes, and that is deliberate.** A
settings file can hold credentials in its `env` block, and a copy under
another name is no longer covered by the ignore rule that keeps the original
out of the repository. Instead, it keeps the original in memory. After
writing, it reads every file back and checks that it holds what setup meant
and that nothing else in it moved. If one does not, it puts all of them back
the way they were.

`vivac setup claude-code --undo` removes exactly what setup writes and leaves
anything that is not exactly its own. It removes intact owned opening files
and their empty private folders, preserving extra files and shared parents.
An edited opening bundle stays in place, with a warning that it may still run.
Custom opening or guard commands also remain, with a warning. `.claude/`
stays, even empty, because setup cannot tell whether it was there before.
The tree is never part of it: what `init`
wrote, `vivac init --undo` takes back. Right after planting, while the tree
holds no work yet, that is the whole `.vivac/` and its line in this
machine's registry. Once the tree holds work, `init --undo` never removes
it, and says so.

### Why the commands are a bare `vivac`

Never a path to the executable: these files can end up in a repository, and
such a path carries the name of the account that installed it. So `vivac` has
to be on the `PATH` the harness sees.

These are plain files in your project. Commit them if everyone who works on it
uses vivac, and keep them out of version control if only you do. `.vivac/`
never goes in: the tree is this machine's, and one copy per clone would be
several trees pretending to be one. setup says so before it writes, and leaves
a `.gitignore` inside the tree that keeps it out. `vivac check` names a tree
missing that file, and gives the command that takes an already-committed
`.vivac` back out of git.

---

### Claude Code opening context

The module prepares the complete opening text once for `startup`, `clear`,
`resume` or `compact`, using `vivac session start --hook --context claude-module`.
It supplies that snapshot through an owned native attachment, preserving
foreign hook text. Preparation is limited to 60,000 UTF-8 bytes; oversized or
failed preparations supply no Vivac payload rather than a shortened opening.
If the module does not report an opening, because it did not load, was refused
or failed, a command fallback takes its place: it delivers the complete opening
when it fits in the 10,000 characters Claude Code accepts from one command hook,
and otherwise tells the agent that the opening was not delivered and to call
`vivac_brief`. It never shortens the opening, and it stays silent when the
module delivered. The independent prompt check tells the person once per
session that the module is not running, and tells the model as well when no
opening reached it. Native work continues in every case. Messages, delegation
and resumed agents retain
their native behavior; Vivac does not guarantee that the same resumed agent
receives the latest project context.
This transport budget does not establish the active model's context capacity.

Re-run setup to upgrade the original plain-text opening hook. It removes only
exact `vivac session start --hook` command handlers, including those in groups
with foreign handlers. Custom opening or guard commands require review and
prevent an automatic upgrade. Bundle contents must match a compiled version
and its receipt; unknown or edited ownership is not permission to overwrite.
All planned configuration and bundle changes share one transaction. Updating
the engine alone does not replace an installed opening module: re-run setup
and restart the session to load the current bundle. Earlier owned bundles are
recognized for upgrade, including versions that blocked native continuations.

`vivac doctor claude-code` checks bundle integrity and the fallback, guard,
prompt and stop hooks. Configuration and an opening receipt do not prove that
the harness loaded the module or delivered its output. An intact bundle can
still be refused by a newer Claude Code: if the guard says the module is not
running, run `claude plugin validate .claude/skills/vivac-opening`,
which reports what the engine refuses to load. The native checks and their
limits are recorded in [Checking instruction delivery](INSTRUCTION-DELIVERY.md).

### Project setup or user setup

Plain `vivac setup <harness>` is project setup, and it stays the default.
`--user` is the other way to install it. Each one gives you something the other
does not:

| | Project setup | `--user` |
|---|---|---|
| Where it writes | the folder you open the agent in | the harness's own configuration folder |
| Where it runs | sessions opened in that folder | every session of that harness on this machine, in any folder |
| Who gets it | anyone who clones the project, if you commit the files | you, on this machine |
| How often you run it | once in each folder you open the agent in | once per harness on each machine |

Choose project setup when the configuration should travel with the code. The
files sit in the repository next to what they serve, so a teammate who clones
it gets the same hooks and server, and nothing runs anywhere else on your
machine.

Choose `--user` when you do not want vivac files in the repository. The main
case is a tree in a parent folder that holds several repositories, because no
harness except OpenCode reads a parent folder's project configuration. The cost
is reach: vivac starts in every session of that harness, including in folders
with no tree. There it exits quietly, but it still starts.

OpenCode does read the project configuration of a parent folder, so project
setup in the folder that holds the tree covers the repositories below it. It
does not cover a lane kept in a folder of its own, outside the tree's folder:
OpenCode finds nothing there, and `--user` is what reaches it.

Use one or the other for a tree, not both. With both, the agent sees vivac's
tools twice, and the [section below](#user-level-setup) explains how to remove
the project files.

`vivac init` makes the same kind of choice for norms. A tree it plants scopes
its norms by work, so a norm under a task reaches only sessions doing that
work. A tree planted before 0.24.0 keeps the `legacy` scope, because its norms
were filed for the old reading and moving them without review would change what
every session is told. A person who has read them with `vivac rules` can switch
with `vivac scope work`. See
[Which norms reach a session](USAGE.md#which-norms-reach-a-session).

### User-level setup

```sh
vivac setup claude-code --user
vivac setup codex --user
vivac setup antigravity --user
vivac setup opencode --user
```

For one case: the tree lives in a parent folder that holds several
repositories, you open Claude Code, Codex or Antigravity inside one of them, and you do not
want vivac files in any repository. None of them reads a parent folder's
project configuration from a repository of its own, but all three read their
own configuration folder everywhere. `--user` installs there, once, and needs no
tree: it resolves none, plants none, and runs from any folder. Everywhere
else, run plain `vivac setup claude-code`, `vivac setup codex` or
`vivac setup antigravity` in the folder that holds the tree. OpenCode, which
reads a parent folder, needs `--user` for lanes kept outside the tree's folder.
The rest of this section describes Claude Code; the other three follow it.

Here `~` is the home folder the harness itself reads. On Windows that is
`USERPROFILE`, and `HOME` only when `USERPROFILE` is unset: no harness reads
`HOME` there, and one left over from an older profile would send setup to a
folder no harness reads. Elsewhere it is `HOME`. vivac's own store does not
follow this; it stays in `VIVAC_HOME`, or under `HOME`.

It writes only inside Claude Code's configuration folder, `CLAUDE_CONFIG_DIR`
when that is set and `~/.claude` otherwise, and never touches `~/.claude.json`:

| Where | What |
|---|---|
| `settings.json` | the same hook commands project setup writes, merged into what is there |
| `skills/vivac-migrate/`, `skills/vivac-agents/`, `skills/vivac-artifacts/` | the three skills |
| `skills/vivac-opening/` | the opening bundle, whose `plugin.json` also starts `vivac mcp`, so no `.mcp.json` is needed anywhere |

The commands are a bare `vivac`, so it has to be on the `PATH` Claude Code
sees. Outside a tree the hooks exit quietly and the server starts with no
tools. It asks first, takes `--dry-run` and `--yes`, merges, refuses what it
cannot parse, and a second run finds nothing to do, all as above.

In a folder with no tree whose repositories are clones of a project vivac
already tracks, the first session of the day offers to add the folder to that
project's tree as a lane of its own, and the agent does it with
`vivac init --join <project> --yes` once you say yes. Any other folder with no
tree stays quiet.

**Remove the project setup from the trees you use this way.** While a tree
keeps it, the agent there sees vivac's tools twice, and Claude Code opened in a
repository below that tree still finds the tree's `.mcp.json`, asks whether to
use it, and records the answer in that repository's
`.claude/settings.local.json`.
After it writes, and in `--dry-run`, it lists the trees this machine knows
that have a project `.mcp.json` entry or opening bundle, with the command that
takes each one off: `cd <folder> && vivac setup claude-code --undo`. It never
changes them itself.

`vivac setup claude-code --user --undo` removes only what it wrote: its hook
entries, the three skills and the opening bundle, by the same ownership rules
as above, so an edited file is kept and reported. It leaves the rest of
`settings.json` in place, and the configuration folder itself. When
OpenCode's user setup was reading the skills from this folder, it says so,
with the command that gives OpenCode its own copy. `vivac doctor` reports a tree with no project files as set up at user
level when it finds the hooks and the bundle there.

`vivac doctor` also names each harness whose own configuration folder is on
this machine but that has neither setup for the lane, with the `--user`
command that adds it. A session there runs without vivac and nothing else
says so. It is a warning, so it does not change the exit code. Doctor did
look, so the line reads `[warning]` rather than `[unverified]`. Where OpenCode's
configuration folder holds an `opencode.jsonc`, which setup refuses, the fix it
gives is to move what that file holds into `opencode.json` first.

#### Codex

`vivac setup codex --user` writes only inside `CODEX_HOME`, or `~/.codex` when
that is unset or empty, and refuses with "Nothing written" if the folder does
not exist. It never writes to `~/.agents` or to a project:

| Where | What |
|---|---|
| `config.toml` | the `vivac` server, between the same marker comments project setup uses |
| `hooks.json` | the same five hooks and commands project setup writes, merged into what is there |
| `skills/vivac-migrate/`, `skills/vivac-agents/`, `skills/vivac-artifacts/` | the three skills |

Conflicts, merging, `--dry-run`, `--yes` and a second run work as in project
mode. **Approve the hooks in Codex**: it runs a hook only after you approve it,
and vivac never writes that approval. Open Codex and use `/hooks`; the project
does not need to be trusted.

**Remove the project setup from the trees you use this way.** Codex does not
deduplicate identical hooks across user and project, so while a tree keeps its
`.codex/` setup, every vivac hook runs twice there and the agent sees the tools
twice. The run lists the trees this machine knows that have it, with
`cd <folder> && vivac setup codex --undo`, and never changes them itself.

`vivac setup codex --user --undo` removes its hook entries, its marked server
block and the three skills, and keeps both files and `CODEX_HOME` even when
they are left empty. The approvals Codex stored under `[hooks.state]` in
`config.toml` are Codex's own and stay. `vivac doctor` reports a tree with no
project files as set up at user level when the hooks and the server block are
intact there.

#### Antigravity

`vivac setup antigravity --user` writes inside `~/.gemini/config`, which
the CLI, the IDE and the app all read in every folder, and refuses with "Nothing
written" if that folder does not exist. Antigravity has no variable that moves
this folder. The one file it writes outside that folder is the CLI's
`~/.gemini/antigravity-cli/settings.json`, and only when the CLI has run here.
It never writes to a
project's `.agents/`, to `~/.agents` or to `~/.gemini/antigravity/`:

| Where | What |
|---|---|
| `hooks.json` | the `vivac` hook group, as project setup writes it, merged into what is there |
| `mcp_config.json` | the `vivac` server, as `vivac mcp --context antigravity`, merged into what is there; a file that is empty counts as `{"mcpServers": {}}` |
| `skills/vivac-migrate/`, `skills/vivac-agents/`, `skills/vivac-artifacts/` | the three skills, Antigravity's alone here |
| `../antigravity-cli/settings.json` | eight rules under `permissions.allow`, `mcp(vivac/vivac_add)` and the same for `decide`, `done`, `note`, `park`, `pop`, `push` and `save`, added after whatever rules are there |

**Why the CLI gets permission rules.** Antigravity approves an MCP tool
without asking only when the tool says it just reads, and the tools that
write to the tree do not. If a write is not approved, Antigravity tells the
model not to try again, and the model writes nothing to the tree for the rest
of the conversation. Measured with the CLI 1.5.26: two sessions of six turns
without the rules ended with no nodes, and three with them wrote on every
turn. The rules cover the tools that only write nodes, which pass through the
redaction guard. `vivac_agents`, `vivac_arm`, `vivac_artifacts` and
`vivac_declare` still ask, because they touch files outside the log or set
commands somebody will run later. Setup never touches `permissions.deny` or
`permissions.ask`, refuses when `permissions` is not an object or `allow` is
not a list, and writes nothing there if the `antigravity-cli` folder does not
exist. The app and the IDE do not read this file.

The app starts this server once, from its own install folder, for every
conversation, and asks for its tools before any conversation exists. So with
`--context antigravity` the server lists its tools wherever it starts, and
each call finds its own tree: the folder the hooks kept for that
conversation, or else the folder the server started in, which is the
workspace in the IDE. A conversation with no tree gets an error saying so,
never another conversation's tree. Without `--context`, the server is what
project setup and the other harnesses run: started outside a tree, it lists
no tools. An entry an earlier vivac wrote as plain `vivac mcp` is replaced by
the next run, and `vivac doctor` reports it until then.

Conflicts, merging, `--dry-run`, `--yes` and a second run work as in project
mode. Antigravity keeps `~/.gemini/antigravity/mcp_config.json` as a link to
`mcp_config.json` here, and setup writes through a link, so it stays one. The
CLI does not read a project's `.agents/mcp_config.json` at all but does read
this one, so `--user` also gives CLI users the vivac server.

**Remove the project setup from the trees you use this way.** A hook group
with the same name at both levels is merged and runs once, but the IDE and the
app may show the vivac server twice in a tree that keeps its `.agents/` setup.
The run lists the trees this machine knows that have it, with
`cd <folder> && vivac setup antigravity --undo`, and never changes them itself.

`vivac setup antigravity --user --undo` removes the `vivac` hook group, the
`vivac` server, the three skills and its eight permission rules, and keeps the
files and the folder even
when they are left empty (`{}` and `{"mcpServers": {}}`). `vivac doctor`
reports a tree with no project files as set up at user level when the hook
group and the server are intact there.

#### OpenCode

`vivac setup opencode --user` writes only inside OpenCode's configuration
folder, `$XDG_CONFIG_HOME/opencode` when that is set and `~/.config/opencode`
otherwise, on Windows too, and refuses with "Nothing written" if that folder
does not exist:

| Where | What |
|---|---|
| `plugins/vivac.ts` | the plugin project setup writes, byte for byte |
| `opencode.json` | the `vivac` server, merged into what is there; an `opencode.jsonc` beside it is refused, as in project mode |
| `skills/vivac-migrate/`, `skills/vivac-agents/`, `skills/vivac-artifacts/` | the three skills, each only if OpenCode does not already read it elsewhere |

OpenCode also reads the skills under `~/.claude/skills` and `~/.agents/skills`,
so with Claude Code's user setup in place it already has all three. Setup does
not copy a skill OpenCode finds there, and its plan names the file OpenCode
reads. It removes a copy it made earlier, and the folder that held it, once the
other one is there. Each setup keeps to its own folder, so the two can
disagree for a while: set up Claude Code after OpenCode and OpenCode reads the
skills twice, undo Claude Code's and it reads none. Each of them says so, with
the command that fixes it, `vivac setup opencode --user`, and
`vivac setup --refresh` (which `vivac update` runs) does it too. Those are the
folders in the home folder: `CLAUDE_CONFIG_DIR` does not move what OpenCode
reads, so with it set elsewhere the skills are copied.

**Remove the project setup from the trees you use this way.** While a tree
keeps `.opencode/plugins/vivac.ts`, the plugin runs twice there and the agent
sees the tools twice. The run lists the trees this machine knows that have it,
with `cd <folder> && vivac setup opencode --undo`, and never changes them
itself.

`vivac setup opencode --user --undo` removes the plugin, the `vivac` server and
the skills it wrote, never the ones in `~/.claude/skills`, and keeps
`opencode.json` and the folder even when they are left empty. `vivac doctor`
reports a tree with no project files as set up at user level when the plugin
and the server are intact there.

### Bringing every setup up to date

```sh
vivac setup --refresh [--dry-run]
```

A new vivac can write more than the one that set a place up: a hook, a skill,
a changed server entry. `--refresh` looks at every place this machine has a
setup in, the user level of each of the four harnesses and each folder the
registry knows, and lists the ones the current version would write
to. A place counts as set up when its `--undo` would find something to take
off, and what it would write is read the way `vivac setup <harness>` reads it
before it asks, so the two cannot disagree. It takes no harness, no `--user`
and no `--undo`.

With a terminal it shows that list, asks once, and on a yes runs the setup of
each place in its own folder, with `--yes` and `--user` where it applies. A
failure there is printed and the rest still run. Without a terminal it only
shows the list, and `--dry-run` shows it and closes there. It refuses `--yes`
on purpose: it can write in other projects, so it asks a person.

What setup did not write is never touched. A place where setup refuses, an
edited skill or a server entry of someone else's, is listed apart, with the
command that shows why, and `--refresh` leaves it as it is.

After `vivac update` installs a newer vivac, or finds it already there, it
runs `vivac setup --refresh` with the new binary, since only the new one knows
what it would write.

## Codex

```sh
vivac setup codex
```

The same pieces, in the three places Codex reads inside a project:
`.codex/config.toml` gets the server, `.codex/hooks.json` gets `SessionStart`,
`SubagentStart`, `UserPromptSubmit`, `PreToolUse` on `apply_patch` and `Bash`, and `Stop`
running the session commands, and
`.agents/skills/` gets the same `vivac-migrate`, `vivac-agents` and `vivac-artifacts` workflows.
Nothing goes in your own configuration directory.

It refuses where there is no tree, and that refusal is the same argument
that used to make setup plant one: a project with integration files and no
tree has hooks that exit 0 in silence for ever, and nobody finds out.
Leaving that behind is not a cheaper setup, it is setup undone. So the
requirement stands and only the means changed — it names the `vivac init`
to run, and writes nothing until the tree is there.

It merges, and it can be taken back, the same way the Claude Code side does
and by the same rules: it adds to a file rather than replacing it, keeps
every key it does not own where it was, refuses a file it cannot read and an
entry under its name that it did not write, and a second run finds nothing
to do. `vivac setup codex --undo` removes exactly what it wrote and leaves
anything that is not exactly its own, `.codex/` and `.agents/` included; the
tree is never part of it.

The server goes into `config.toml` between two marker comments, which is how
a later run knows which lines are its own without this binary carrying a
TOML reader it needs for nothing else. A block with one marker and not the
other is left alone and named, by both directions: where it ended is a guess,
and this tool does not guess.

**Running it is yours to do, not the agent's.** Once `.codex/` and
`.agents/` exist, Codex keeps both read-only inside its own sandbox, so an
agent working in the project cannot run setup here again, merge it or take
it back. What an agent can do is create them on a project that has neither.

**Two things setup cannot do for you either**, and it says both when it
finishes. Codex reads nothing under a project's `.codex/` until the project
is trusted, which lives in your own configuration, not the project's. The
first time Codex opens the folder it asks: say yes. If it does not ask, setup
prints the lines to add to `~/.codex/config.toml` yourself. And every hook is
approved on its own, against its hash, with `/hooks` inside Codex: the first
time, and whenever setup upgrades a handler or adds the subagent handler.

**When the project's instructions live in `CLAUDE.md`**, with no `AGENTS.md`
anywhere from the folder up to the repository root, setup says that too.
Codex reads `CLAUDE.md` only when its own configuration names it as a
fallback, so what the file says may never reach a Codex session. setup only
looks at which files exist and never opens them. It does not offer to write
an `AGENTS.md`, because a second copy drifts away from the first. What governs
the project belongs in the tree, which the brief hands to every agent, and the
vivac-migrate skill is what brings it in. The reverse needs no warning: since
version 2.1.277, Claude Code reads `AGENTS.md` on its own when there is no
`CLAUDE.md`.

Codex's session and subagent opening handlers run
`vivac session start --hook --context codex`.
It returns one JSON response containing the complete opening text and custody
notices. Setup makes the handler synchronous and sets `additionalContextLimit`
to `0`, avoiding Codex's default saved-file preview. The producer enforces a
separate ceiling of 60,000 UTF-8 bytes for that context. If the complete text
cannot fit, it returns `continue: true` with an explanation and no context,
rather than a truncated opening. Native work remains available. This ceiling
is a vivac transport budget, not a promise
about the active model's context window or account access.

Run setup again to review an upgrade from the original plain-text opening hook;
the changed handler must also be approved in Codex. Setup preserves foreign
hooks and reports custom commands or execution settings for review. The brief's
1,500-token budget counts the tree, not the guidance the hook appends after it,
and it remains soft: the spine, the pillars and the project-wide invariants
survive even when they exceed it. What it does trim, it names, each section
with the command that shows it whole. Configuration and successful emission do
not prove reception.
Check received context before replacing instruction files. See
[Checking instruction delivery](INSTRUCTION-DELIVERY.md).

`SubagentStart` prepares fresh context for the native child identifier and
delivers it as extra developer context, without copying the parent's
conversation. Re-run setup on an existing three-hook installation to add this
handler, then approve it in Codex. On the tested Codex CLI 0.163.0, rejecting
preparation does not prevent the child from starting. Doctor distinguishes a
correct handler definition from unverified reception and reports this consumer
limit; setup does not install a tool guard or promise to stop such a child.

### Walked end to end

A real Codex session was walked end to end on 22 September 2026: the server
resolves once the project is trusted, the skill is offered to the model, the
opening hook puts the brief into the agent's context, and the closing hook
leaves its stop. Setup merges with what is already there, runs twice without
writing anything the second time, and takes itself back, the same way the
Claude Code side does and through the same three flags. The tree is neither
side's: `vivac init` plants it once, and both harnesses read the one it left.

One step of that walk is not measured and cannot be: approving each hook
inside Codex is something a person does, once, and looking at a person is not
a measurement.

## Antigravity

```sh
vivac setup antigravity
```

Antigravity's CLI, app and IDE read the same `.agents/` folder, so one run
serves all three. `.agents/mcp_config.json` gets the server and
`.agents/hooks.json` gets a hook group named `vivac`, with `SessionStart`,
`PreInvocation`, `PreToolUse` on `read_file` and `run_command`, and `Stop`
running the session commands with `--context antigravity`. `.agents/skills/` gets the same three workflows Codex
reads from there. Nothing goes in your own configuration directory. It refuses
where there is no tree, merges and takes itself back by the same rules as
Codex. The skills belong to both harnesses: undoing one leaves them while the
other is still set up.

`SessionStart` puts the brief into a new conversation. `PreInvocation` runs
before every call to the model, and only the first call of a turn does
anything: the others exit before the tree is read. That first call injects
what `UserPromptSubmit` gives the other harnesses, and nothing when there is
nothing to say, because whatever a hook injects stays in the conversation.
`Stop` closes the turn as it does in Codex. `PreToolUse` only keeps the
[secrets the agent read](USAGE.md#secrets-the-agent-read) and says nothing:
Antigravity's hook before a tool can only pass text by refusing the call, and
vivac never refuses one, so the norms of a file do not reach Antigravity. Commands the agent runs carry
`ANTIGRAVITY_CONVERSATION_ID`, so they answer for the folder the conversation
started in, as described in [Lanes](LANES.md).

A subagent runs in a conversation of its own, and its hooks name the
conversation that started it as their root. None of the three does anything
for it: a subagent neither opens a vivac session nor gets anything from one.
Otherwise every subagent would show up as a second session working in the
lane.

Antigravity has no event for a resumed conversation or for a compaction, so
the first call of each turn looks for both:

- **Resumed.** The turn runs under a different Antigravity process from the
  one that was handed the brief, which is what resuming with `-r` is. The
  process is the nearest one above the hook that is not a shell, told apart by
  its id and the time it started.
- **Compacted.** The conversation's transcript gained a checkpoint step, which
  is what `/compact` writes. Only the kind of each step added since the last
  turn is read. The transcript's path and content are never kept, printed or
  written to the log.

Either way, the turn gets the whole opening again, and the log records a
session opening with `resume` or `compact` as its source. If the process or
the transcript cannot be read, nothing is delivered again, and the
conversation keeps the brief it has.

The app and the IDE keep one long-lived process, so opening an old
conversation there again is not a resume. Claude Code does not hand a session
that is still open a new brief either.

Measured with the Antigravity CLI 1.5.23, in print mode and interactively.
The app and the IDE read the same files, but were not part of that check.

**Approving the tools.** Antigravity asks before an MCP tool runs, unless the
tool says it only reads. The app, in its default mode, asks even then: it
asked for `vivac_find` and `vivac_why` as well as `vivac_decide`. The IDE
asked for `vivac_push` and `vivac_add`. Both offer "Yes, and always allow",
which is the answer to give, since the agent writes to the tree only through
these tools. A mode that runs tools without asking, such as the app's Turbo,
asks nothing. The CLI asks for the tools that write; user setup gives it
rules for those, as described above, and project setup does not. Setup
prints this when it finishes. Checked by hand on 17 December 2026.

### Walked end to end

A real CLI session was walked end to end on 3 December 2026: the opening puts
the brief into a new conversation, a second conversation in the same folder is
told about the first and the first is told about the second, a command the
agent runs answers for the conversation's folder, the server answers, and the
closing hook leaves its stop.

## OpenCode

```sh
vivac setup opencode
```

OpenCode runs no command of its own when a session opens or a turn ends. What
it offers instead is a plugin, so `.opencode/plugins/vivac.ts` is one. The
plugin holds none of vivac's rules: it runs the session commands with
`--context opencode`, hands them the session's id and folder, and passes on
what they print. `opencode.json` gets the server, and `.agents/skills/` gets
the three workflows Codex and Antigravity read from there, which OpenCode
reads too. It refuses where there is no tree, merges and takes itself back by
the same rules as the others, and the skills stay while any harness that
shares them is still set up. An `opencode.json` that is not plain JSON,
comments included, or one with an `opencode.jsonc` beside it, is left alone,
and setup prints the entry to add by hand. An `opencode.jsonc` on its own is
left alone too, and setup says to move what it holds into `opencode.json` as
plain JSON and run it again.

The plugin answers three OpenCode hooks:

- **The prompt hook** runs once for each message you send. The first time the
  plugin sees a session it runs `vivac session start`, and then `vivac session
  prompt` on every message.
- **The context hook** runs before every call to the model and runs nothing
  itself. It adds the brief, and whatever the prompt command said for this
  turn, to what the model is sent.
- **The tool hook** runs after `read`, `write` and `edit`, hands `vivac session
  tool` the file's path, and appends the norms of that file to the tool's
  result. After `grep` and `shell` it runs only when the path or the command
  names a file that may hold secrets, and only to keep the
  [secrets the agent read](USAGE.md#secrets-the-agent-read).

What the context hook adds never enters the conversation's history:

- the brief reaches every call, also after the session is resumed in another
  process or compacted;
- a notice meant for one turn is gone by the next;
- a compaction runs `vivac session start` again, so the brief comes back fresh,
  as it does in Claude Code.

The end of each turn runs `vivac session end`. The prompt command also gets
what you typed, which it reads in memory for node aliases and never writes;
the tool command gets a file's path, and keeps it no longer.

A subagent runs in a child session of its own. The plugin asks OpenCode whether
a session has a parent, and a child neither opens a vivac session nor gets
anything from one. Otherwise every subagent would show up as a second session
working in the lane.

Commands the agent runs carry `OPENCODE_SESSION_ID`, so they answer for the
folder the session started in, as described in [Lanes](LANES.md). A subagent's
commands carry its own id, which vivac never saw, so they answer for the folder
they run in.

Measured with OpenCode 2.4.4 through `opencode run`. The TUI and the background
service load the same plugins, but were not part of that check. OpenCode 1.x
loads plugins through a different interface and is not supported.

setup takes three flags, and they read the same on every side: `--dry-run`,
`--yes` and `--undo`. The four that decide where the tree lives — `--join`,
`--new-tree`, `--name` and `--lane-name` — are `vivac init`'s, because
which tree a folder belongs to has the same answer wherever the agent is
opened. Typing one of them at setup says so and names the command to run,
rather than failing as an unknown flag.
See [where it is measured](../README.md#where-this-is-measured).

`Stop` runs on every turn rather than once at the end, so the last stop does
not depend on the session closing cleanly. The stop is only saved if the tree
changed since the previous one: a stop that repeats identically is not a stop,
it is a log.

The hook prints nothing, so a stop you expected and did not get looks the same
whatever the cause. `vivac session end --dry-run` tells them apart without
writing anything. It says what closing would do now, and what the hook decided
the last time it ran in this folder: the stack was empty, nothing had changed,
another write held the tree, or which stop it wrote. With no record at all,
the harness did not run it, which is what a hook still waiting for approval
looks like. The hook leaves that verdict in a small file next to the clock
described below, never in the log.

`UserPromptSubmit` runs on every message you send, and almost always says
nothing. It speaks only when the agent has worked ten minutes, added up
across its turns, without writing anything to the tree. The time you take to
answer does not count: `Stop` closes each turn's clock and the next message
opens it again, so an agent that wrote something and then waited an hour for
you is not told it has gone quiet. When it does speak, the agent reads one
line saying how long it has worked, and that anything that happened since, a
choice, a finding, work done, goes in the tree before it answers. Having
spoken, it keeps quiet for ten minutes. It never blocks your message and
never writes to the log; the clock lives in a small file under the system's
temporary directory. Long sessions are where the seams
fade: the brief arrives when a session opens, not in the turn where the work
happens.

It also speaks when your message names a node whose branch holds norms the
brief does not carry, and lists them, each once per session. `PreToolUse`
does the same for a file a tool is about to read or edit, when a norm or its
work governs that file. Neither ever refuses: the note travels with the
call. Which norms come through each door is in
[Which norms reach a session](USAGE.md#which-norms-reach-a-session).

The ordinary plain-text start hook, prompt and end commands stay quiet and
exit 0 where there is no `.vivac/`. Claude's module producer instead returns
JSON with `status: absent`, and the command fallback prints nothing. Its
independent guard checks the module status: a valid `absent` status is silent,
while a missing or invalid status adds an unverified-context warning, once per
session, except where neither the working folder nor `CLAUDE_PROJECT_DIR` has a
tree: there it only answers `{"continue":true}`. All of them permit native
continuation. `vivac mcp` also starts where there is no tree, serving no tools.

### Walked end to end

A real `opencode run` session was walked end to end on 3 December 2026: the
brief reaches every model call, after resuming the session in a new process
and after compacting it too, a command the agent runs answers for the
session's folder, the server answers, two sessions in the same folder are each
told about the other, a subagent opens no session of its own, and the end of
every turn reaches vivac. The interactive TUI loads the same plugins but has
not been walked.

---

## Any other harness

What the hooks call is `vivac session start`, `vivac session prompt`,
`vivac session tool` and `vivac session end`, which are commands like any other. `--hook` makes them speak to a harness instead of
a person: the brief goes out as plain text, and what kind of start it was is
read from what the harness passes in. So each can be run by hand to see
exactly what a hook would do. `session end` by hand writes the stop it finds
due, the same as its hook; `--dry-run` looks without writing.

**Any harness that can run a command when a session opens, and put its output
in the agent's context, can call the same one.** Any MCP client can run
`vivac mcp`. What setup writes for you today is Claude Code's configuration
and Codex's.

---

## MCP

The tree as tools an agent can call. `vivac setup claude-code` writes the
server into the `.mcp.json` of the folder you open the agent in, and the first
time it sees it, it may ask whether to use it: say yes. Any other MCP client
runs `vivac mcp`.

**Fifteen tools.** Five are reads: `vivac_brief`, `vivac_find`, `vivac_why`,
`vivac_open` and `vivac_rules`. Ten are writes: `vivac_push`, `vivac_pop`,
`vivac_done`, `vivac_add`, `vivac_decide`, `vivac_note`, `vivac_park`,
`vivac_save`, `vivac_arm` and `vivac_declare`. The server speaks JSON-RPC over
standard input and adds no dependency: it is the binary you already installed.

**A client with no hooks still knows where to start.** The hooks open a
session with the brief and the seams to write at. A client that speaks only
MCP gets neither, so the answer to `initialize` carries a few lines of
instructions: call `vivac_brief` first when no brief opened the session, read
`vivac_rules` before deciding and `vivac_find` before investigating, and which
write goes with which seam. Outside a tree they say only that there is none.

Fifteen and not more, because every tool costs context in every session the
agent ever opens, so **the list is a budget and not a catalogue.** Eight of
the writes are the seams of the work: opening something, closing it, closing
a record or something finished elsewhere, parking it, noting it, deciding, and
the safe stop. The other two are the seams of governance: arming a rule with
the command that checks it, and declaring what a decision was judged against.
Nothing else got in. `vivac_done` never closes over open closure conditions,
and nothing that discards a node is a tool: those stay at a terminal, where a
person is looking.

### The same budget governs what comes back

`vivac_open` returns each front as five fields — alias, kind, state, title and
lineage — rather than the whole node, because the answer to what is unfinished
is a list of names and where they hang; `vivac_why` on an alias brings the
rest. It used to return the node, which over ten thousand nodes meant
1,993,053 bytes where 599,012 will do. **A payload nobody asked for costs the
same context as a tool nobody calls.** For the same reason it returns the ten
fronts `vivac open` prints, with the total and a count by kind, and the whole
list only when `all` asks for it: a tree with seven hundred open fronts handed
every one of them to any agent that asked what was pending.

`vivac_why` follows the same rule for everything but the node you asked about,
which still comes back whole. The ancestors on its path carry their bodies
clipped the way the prose clips them, and its siblings, children and blockers
come back as handles. It used to return every one of them whole: `why --json`
on a node deep in this project's own tree weighed 86,894 bytes against 3,685
for the prose, and weighs 7,139 now. Across every node of three real trees,
this one among them, the JSON went from 8.8, 6.7 and 5.7 times the prose to
1.5, 1.8 and 2.1.

### What crosses projects, and what does not

`vivac_find` takes `everywhere` and `vivac_why` takes `project`, the same two
questions the command line answers. They arrived together on purpose: a hit
from another tree carries an alias, an alias means nothing outside the tree
that issued it, and finding without being able to open would be half an
answer.

**What crosses is the project's name, never its path** — a path carries
whatever the account and its directories happen to be called, and through a
tool that lands in a model's context. No write tool takes a project: writing
into a tree you are not standing in is a larger permission than reading one,
and nobody has asked for it.

**A project can keep what it knows to itself.** Work for one client has no
business turning up in the session of another's. `vivac share off`, run in
that project, closes it: from every other project, `find --everywhere`,
`vivac_find` and `check --gates` leave it out and say only how many they left
out, and
`--project` and `vivac_why` refuse to open it. From inside the project itself
nothing changes. Projects start open; `init` says so when it plants a tree.

Closing asks nothing, since it can only keep more in. Reopening, `vivac share
on`, asks a person at a terminal and takes no `--yes`, so an agent running
commands cannot reopen what somebody closed, and neither command is a tool.
That guards the command, not the file: the mark is one field in
`.vivac/config`, and whoever can edit that file can change it. Deleting it
does not reopen the project. vivac rebuilds a missing config from the log
closed, with a new project id, and says so, because whether the project
shared lived only in the file that is gone: opening by mistake is a leak
nobody can take back, and closing by mistake is one `vivac share on` away.
Until the project itself rebuilds it, every other project reads it as
closed, and a read from elsewhere never writes it. A vivac older than
0.17.19 rebuilds it open, and one older than 0.17.7 does not know the field
and reads a closed tree like any other.

### Nothing destructive is reachable from here

`abandon` discards a node and everything below it, and through a tool that
would happen without anybody seeing a command. It stays on the command line,
where somebody is looking. So do the operations that reshape a tree rather
than record work — closing over open closure conditions, blocking, flagging,
restoring a safe point. Those belong to whoever maintains the tree, and
they have a terminal.

### Why the writes are here at all

The command line cannot be where an agent writes. Starting the process is
8.2 ms at the median, more than the whole 5 ms budget the performance pillar
sets for writing a node, and no process design brings that down.

Over MCP the server folds the tree once and keeps it, so a write is an append
against a tree that is already there: **0.6 ms at p99 over ten thousand
nodes**, and flat in the size of the tree, because what used to grow with it
was the fold. A read straight after a write no longer pays for a second one
either.

That correctness rests on a staleness check, not on trust: if another process
wrote to the log, the tree is folded again before the operation. Eight tests
assert that what the server holds after a write equals a fresh fold of the
log, because a fast write that quietly drifts from the record would be worse
than a slow one.

### Hooks and tools are not the same offer

A hook fires whether or not anybody wanted it; a tool is called only if the
agent decides to. So the brief still arrives through `SessionStart`, where
nothing has to choose it — `vivac_brief` is for asking again mid-session, not
for the opening.

> [!IMPORTANT]
> **On Windows, run `vivac update` before updating.** A running `vivac mcp`
> holds the executable open, so `cargo install vivac` cannot replace it and
> fails with an access-denied error — *os error 5* — that names neither MCP
> nor this command, and so does not lead back to the cause. `vivac update`
> sets the running copy aside and, once you answer yes, installs the new
> release itself; the sessions already open keep the old version until they
> restart. Linux and macOS replace a running binary without complaining.

---

## Where it stores things

The store is `.vivac/` in the project: three files — the log, the config, and
a derived index that can be deleted without changing any command's output.

There is a second place, and it is the only thing this binary puts in your
home directory: `~/.vivac/`, one per machine, holding a registry of the trees
the machine has seen. A project enters it by being used — every command
already knows the root it is standing in, so registering it is an effect of
the work rather than a step to remember, and nothing goes looking through your
disk. Entries are keyed by the id of each project's first event, so moving a
directory reads as the same project at a new path instead of a second one.
`VIVAC_HOME` points the whole thing elsewhere.

The search that finds a project walks up looking for a `.vivac/`, and this is
one, so it skips it: a directory under your home with no project above it
refuses rather than resolving to your home. What it skips is recognised by
holding the registry, not by sitting at a particular path, which is what keeps
the rule true once `VIVAC_HOME` has moved the store.

**It holds absolute paths and it stays here.** Nothing sends it anywhere, and
it lives outside every project, so no repository carries it off by accident.
Deleting it costs you the list until each tree is next used, and costs no tree
anything at all.
