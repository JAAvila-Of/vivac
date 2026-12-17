# Lanes

A tree records one product. Work on that product happens in folders — one
today, three by Thursday, and rarely the same three next month. A **lane** is
one of those folders, seen from the tree.

That is the whole idea, and the rest of this page is what follows from it.

## Two shapes, and both of them are ordinary

### Several branches in one folder

One checkout, and you move between branches in it all day. The work does not
change folders; the branch under it does.

A tool that tied its record to the branch would fork the record every time you
did, and you would come back to a hotfix branch to find the tree empty — not
because nothing was recorded, but because it was recorded somewhere you were
not standing.

### One product in several folders

The same product, checked out more than once: a clone for the feature, another
for the release you keep having to patch, a third on a machine you only use on
Tuesdays. Same product, same history, different folders.

A tool that tied its record to the folder would give you three trees for one
product, and the question this whole tool exists to answer — *what was this
born from?* — would have three different answers depending on where you were
standing when you asked.

### The one in between

A linked worktree is both at once: one repository, several folders, a branch
checked out in each. What it becomes depends on where the session working in it
was born.

**A worktree you open a session in is its own lane**, because that is where the
session lives, even though it shares a repository with the lane it was made
from. You do not run anything to make that happen: it becomes a lane the first
time something writes from it, and not a moment earlier.

**A worktree an agent creates and works in, from a session that started
somewhere else, is a site of that session's lane** — not a lane of its own. The
stack and the focus stay where the session started; what the tree records is
where the work landed. Each stop anchors to the worktree's branch and commit,
and names the worktree by its name under `.git/worktrees`, never by its path.
The brief lists the sites that still exist, and `vivac reconcile` says what
changed in each. Delete the worktree and the site is gone from both: a worktree
an agent made to try something this afternoon leaves no lane and no marker
behind.

## What a lane is

A lane is a working folder. It is marked by `.vivac/lane`, which holds an
opaque id, the tree it belongs to, and nothing else — no path, no branch, no
repository. Everything else about that lane lives in the tree's log, where
every lane can see it.

What belongs to the **tree** is the work: the nodes, the decisions, the edges
between them. What belongs to a **lane** is where you are in it: the stack, the
focus, the last stop, the session.

So two people in two folders build one shared history and keep two separate
places in it. And two sessions in the *same* folder share a lane, deliberately:
the folder a session starts in is the unit, not the process. Deliberate does
not mean unannounced: each of them is told when the other is there (see
[What you see](#what-you-see)).

A session stays in the folder it started in. An agent's shell can `cd` into
another worktree halfway through, and Claude Code then runs the session's hooks
from there: the opening after a compaction, every prompt, every stop. Each hook
still answers for the session's own folder. vivac remembers that folder from the
session's first hook: the project folder Claude Code names, or the folder the
session started or resumed in. It keeps the record under its own store
directory, in a file named by a digest of the session id. The tree's log does
not hold the id either: each opening records another digest of it, salted
differently, so reading the log does not give the name of that file. Logs
written before 0.22.6 still hold the id as the harness sent it. Compacting a
conversation therefore never moves the session to another lane, nor makes a lane
of the worktree the shell wandered into; if that worktree belongs to one of the
lane's repositories, it is a site.

Commands the agent runs itself answer for the session's folder too, when vivac
can tell which session they belong to. Three things have to hold: the harness
puts exactly one session id in their environment (`CLAUDE_CODE_SESSION_ID` in
Claude Code, `CODEX_THREAD_ID` in Codex, `ANTIGRAVITY_CONVERSATION_ID` in
Antigravity, `OPENCODE_SESSION_ID` in OpenCode), the session's hooks have already
recorded its folder, and the command runs inside the same tree. When any of them
fails — no id, ids from two harnesses because one was started from the other, a
folder that belongs to another product — the command answers for the folder it
runs in, as it always did, rather than guess whose it is. `vivac init`, `vivac
setup`, `vivac doctor` and `vivac relocate` always answer for the folder they
run in, since that folder is what they are about.

### A lane is not a git branch

This is the sentence to keep.

The branch is a fact about **each write**, not about the lane. When a node is
written, the tree records which repositories that lane declared and what branch
each was on at that moment. Change branch and the lane does not change: not its
id, not its name, not its stack. The next write simply records a different
branch, and the brief tells you the branch moved.

Two consequences worth spelling out:

- **A lane outlives any branch in it.** Branches are created and deleted; the
  lane is the folder, and it is there until the folder is.
- **A node remembers the branch it was born on**, so `vivac why` can tell you
  that a decision came from a branch that no longer exists. That is the point:
  the branch is gone, the reason is not.

The lane's *name* is not its identity either. The name is the folder's name,
and it is recalculated every time `vivac init` runs there. Rename the folder
and the tree keeps showing the old name until the next `init` — the id under
it never moved, so nothing is lost, and nothing is silently re-pointed.

## Setting one up

**Everything on this page is `vivac init`'s.** Which tree a folder belongs
to, what the product is called and which folder becomes a lane have the same
answer wherever you open an agent, so no harness decides any of it. `vivac
setup <harness>` comes after, and only writes the files that harness reads.

### Plant a tree

In the folder that holds the product, with no tree above it and none below:

```sh
vivac init
```

That plants the tree and makes this folder its first lane. The product takes
this folder's name; pass `--name` to give it another one, which is worth doing
when the folder is a version and not the product — a tree planted in `v2` is a
product called `v2` until you say otherwise.

### Add a folder to a tree that already exists

Run the same command in the new folder. If the tree is above it, the folder
becomes a lane of that tree and there is nothing else to say.

If the tree is somewhere else entirely — another clone, another disk — name it:

```sh
vivac init --join "<project>"
```

`--join` takes the project's name or the path to it. Add `--lane-name` to call
the lane something other than the folder's name.

Then run `vivac setup claude-code`, `vivac setup codex`, `vivac setup
antigravity` or `vivac setup opencode` in that folder.
Two folders of one product can take a harness each: what the harness decides
is which files this folder gets, never anything about the tree. Running setup
first says so and names the `init` to run, rather than writing files that
would have nothing to read.

`init` compares repository root commits against projects in its local registry.
It also checks plain local filesystem paths in the repositories' `origin` URLs:
a tree at that source or within two parent directories can supply the same
comparison even if its registry entry was lost. A match stops planting and
offers a choice: `--join` by the existing tree's path, or `--new-tree` for a
separate product, including a deliberate fork. A root commit does not decide
which product you intended.

This is bounded discovery, not a search of the disk. Remote URLs do not reveal
where another local tree lives. Without a registry entry or a usable local
reference, `init` cannot prove that no other tree exists. See
[Setting it up](SETUP.md#checking-before-planting) for its scope and limits.

### Repositories that arrive or leave

`init` records which repositories the folder holds, each by its path and its
root commit. You do not have to run it again when that changes. At the end of
each turn the agent's hooks look at the folder: a repository the lane never
declared is added, and one that is no longer there is taken out. Adding one is
the only time a hook asks git anything, once per new repository.

A repository is taken out only when every folder on the way to it could be
read. One that comes back, say a drive mounted again, is added again at the
end of the next turn.

Two kinds of folder are never declared, by `init` or by a hook: one that is a
lane or a tree of its own, and a linked worktree of a repository already in
the folder. That worktree is a site, so its branch moving is not the lane's
branch moving.

The declaration is what lets a lane receive the norms that cover its files
(`--governs`, in [Usage](USAGE.md)). Those are written against the tree's own
folder, and a file in a lane is matched by the name its repository has there.
A file in a site is matched as a file of the repository the site came from,
wherever the worktree is.

### Finish a lane

When the work in a folder is over, tell the agent the lane is finished. It runs
the command in two steps:

```sh
vivac lane finish [--keep <id>]...                      # the list; writes nothing
vivac lane finish <lane> [--keep <id>]... --yes <code>  # closes exactly that list
```

The first step lists what would close: the open and parked tasks, questions,
goals, findings and assumptions born in that lane. It also lists what stays
open because its work goes on in another lane: a node with open work below it
that another lane started, or one on the stack of a lane that is not finished.
Then it names what deleting the folder would lose, for each of the lane's
repositories and their worktrees: changes not committed, stashes, and commits
on no remote. It also names what git does not keep: the paths each repository
ignores, and the files and folders the lane's folder holds outside every
repository. Folders a build makes again, such as `bin`, `obj` or
`node_modules`, are counted rather than named, and a folder with no file in
it is left out, since deleting it loses nothing. Only names are shown, never
sizes or contents. That warns and never blocks.

Being born in a lane does not make work the lane's own. A finding about the
product, such as keys kept in a repository, stays true after the folder goes.
Name it with `--keep <id>`, once for each node, and it stays open where it was
born, with the lane's own nodes above it. The list shows it apart.

The second step needs the code the list printed. If what would close changed
in between, nothing closes and the new list comes back with a new code, so
what closes is always what you saw. The code covers the `--keep`s too: repeat
them with `--yes`, as the list's last line does.

What closes is marked **closed with its lane**, not done: the tree says the
work stopped there, not that it was finished. Norms and decisions are never
closed. In a tree that scopes its norms by work, a norm that hangs from work
the finish closes stops reaching sessions, the same as when `pop` or `done`
closes it, so the list names those norms and the command that keeps one for
the whole product.

After a `relocate`, the folder it left behind can be finished too. When that
folder was the tree's first one, finishing it closes only what was born there
after the move: what came before belongs to the product. After a later
relocate, the list also shows what that folder wrote while it held the tree,
so read it before you confirm.

A finished lane writes nothing more. Its hooks stay quiet, a session opened
there hears one line saying the lane was finished, and every command that
writes refuses with the same line. Reading still works. The folder keeps its
`.vivac/lane`, marked finished, so it never joins the tree again as a new lane.
After that, delete the folder whenever you like.

```sh
vivac lane reopen <lane>
```

puts back exactly what the finish closed, each node as it was, parked ones
with their reason and date, and leaves alone anything someone changed since.

The folder that holds the tree cannot be finished: the tree lives there.

### Review quiet lanes

```sh
vivac lane review
```

asks git about every lane nobody has opened a session in, written to, joined
or reopened for 30 days, and about every lane whose folder is gone, and gives
each one line as it answers, the quietest first:

```
  gone      old-spike      quiet 90 days · 3 open      vivac lane finish old-spike
  ready     add-api        quiet 41 days · 0 open      vivac lane finish add-api
  holding   fix-report     quiet 62 days · 12 open · outside git: inventory/
```

**ready** means deleting the folder would lose nothing: no uncommitted
changes, no stash, no commits on no remote, nothing git ignores but build
folders, and nothing outside its repositories. **holding** says what would be lost, counting
repositories and worktrees rather than commits, since worktrees of one
repository share theirs. A repository with no remote, or one git did not
answer about, holds the lane too, and so does a lane whose folder this
machine never recorded: what could not be checked is never called safe. Open work never holds a lane on its own. Finishing closes it as *closed
with its lane*, which says it stopped there, not that it was done.

It writes nothing and never finishes anything. A lane it calls ready still
goes through `vivac lane finish <lane>`, whose list and code are what `--yes`
confirms. Like that list, it shows names, never sizes or contents.

### Move a tree

```sh
vivac relocate <destination>
```

**Run it in the folder that holds the tree**, not in one of its lanes. It
copies the log, verifies the copy byte for byte before it removes anything, and
leaves the old folder as a lane of the tree in its new home, so every lane
keeps working and nothing has to be repointed by hand.

When the destination has no `.vivac/` directory, the copy is prepared and
verified in a temporary sibling directory. Its final name appears only once
the log and configuration are complete and synchronized. An error before the
registry records the move leaves the origin intact and attempts to remove only
files created by that attempt. A process killed during preparation can leave
the temporary sibling behind; it is not recognized as a tree at the destination.

An existing hollow `.vivac/` is filled in place, preserving its unrelated files;
the whole-directory publication guarantee applies only to a new directory.
After the registry records the move, an error updating the origin reports the
completed move and directs you to check both folders. This is not a transaction
across the origin, destination and registry.

## What you see

Six surfaces, and each one exists because something happened that you would
otherwise have found out about later.

**The header** names the lane you are in, on every brief.

**`BRANCH MOVED since this lane last wrote`** sits right behind the header when
a repository in this lane is on a different branch than it was on your last
write. It names the repository and both branches, and when it can find where
you left that branch it offers the node to step back into. It is never
truncated — it is a handful of lines by construction, and a brief that dropped
it would be a brief that let you carry on in the wrong place.

**`OTHER LANES since you last wrote here`** lists the lanes that wrote to this
tree since you last did, each with what it is working on. It is the last
section, so a tight budget trims it first — but it is not allowed to disappear
in silence: when it will not fit, it collapses to one line saying how many
lanes wrote, and points at the command below.

```sh
vivac stack --lanes
```

Every lane of this tree, what each is focused on, and when. A lane whose folder
is no longer there is marked rather than hidden.

**`Another session ran a hook in this lane`** is one line, for two agents
opened in the same folder. They share the stack and the focus, so one of them
can push or pop under the other, and neither would notice until its focus was
somewhere it never went. The line comes with the opening while another session
of this lane has run a hook in the last 30 minutes, and with the next prompt
the first time a new one turns up, so the session that was there first hears
about it too. It names no session and no folder, only how many minutes ago the
other one was last seen. It counts sessions of this user on this machine,
because that is where the files it reads live, and only once a session has
had a turn: a session nobody has written to cannot move the stack yet, and
some harnesses start sessions of their own that nobody ever writes to, as
the agent panel in JetBrains IDEs does to check its sign-in. The way out it suggests is a
worktree for each agent: a session that starts in one has a lane of its own.
Only the person can act on that. Claude Code and Codex show the person a
hook's `systemMessage`, so there the prompt hook shows them the notice the
first time each other session turns up, opening included, while the model
reads its own copy. Antigravity and OpenCode show the person nothing a hook
says, so there the model's copy ends by asking it to tell them at the start
of its reply; whether it does is up to the model.

```sh
vivac session others
```

The same question, asked at any time instead of waited for: how many other
sessions of this lane ran a hook in the last 30 minutes, and how many minutes
ago each one did. The session the harness names in the environment is left
out. When the shell names none, or names two because two harnesses are
nested, every session is counted and the output says that the shell's own
may be among them. Asking writes nothing, so the next prompt still carries
its notice.

A session stops counting when its harness says it is over, and otherwise 30
minutes after its last hook. Claude Code says so at once: closing a session or
`/clear` runs `vivac session ended --hook`. Deleting a conversation in
Antigravity deletes its transcript, and vivac, which saw it while the
conversation was open, notices it is gone; it keeps only the conversation's
identifier and which of the app, the IDE or the CLI it belongs to, never the
transcript's path or content. Deleting a session in OpenCode, from its
session list or with `opencode session delete`, sends plugins a
`session.deleted` event, and vivac's plugin passes it on for a session that
ran a hook since OpenCode's server started; for any other, the 30 minutes
apply. Codex says nothing, so there
only the 30 minutes apply: vivac knows when such a session last did
something, not whether its window is still open.

**`vivac why <id>`** says where each node was born: the lane, the repository
and the branch. When that branch is not the one you are on now, it says so.

**`N lanes quiet for 30 days or more`** is one line, for lanes nobody has opened
a session in or written to for that long, and for lanes whose folder is gone. A
finished lane and the folder that holds the tree are never counted. The work in
a folder usually ends somewhere vivac cannot see, a deploy or a merge on another
remote, so the tree never hears of it and the folder stays on disk. The line is
read from the tree alone and never asks git, which keeps the brief fast. What
each of those lanes would lose is the job of the command it points at:

```sh
vivac lane review
```

## What it does not do

- **It does not merge trees.** One tree per product. If you find yourself with
  two trees for one product, `relocate` and `--join` are the way back to one;
  there is no command that fuses two histories, and there will not be one,
  because a merged provenance that guessed at its own edges would be worse than
  two honest trees.
- **It does not delete a folder.** Finishing a lane closes its open work and
  marks it finished; the folder and what is in it are yours to remove. It
  never closes a norm or a decision. A lane
  whose folder is gone without being finished is marked in `stack --lanes`
  and dropped from OTHER LANES, and its history stays where it was.
- **It does not guess whether anything merged.** It reports that a branch
  changed. It never diffs two branches to decide whether the work on one
  arrived in the other — that is git's question, and a wrong answer to it would
  be silently wrong.
- **It does not sync machines.** A tree is a file on a disk. Two machines with
  two trees for the same product have two trees, and nothing reconciles them
  behind your back.

## Four ways to get this wrong

**Copying `.vivac` into another folder.** A copy carries the tree's identity,
so both folders claim to be the same tree. This is noticed: the brief opens by
saying this tree looks like a copy of another, and says which. Take the warning
seriously — the fix is to delete one and join it properly.

**Committing `.vivac`.** It is this machine's record; a copy of it in every
clone would diverge from every other copy within a day. `vivac init` writes a
`.gitignore` inside `.vivac` that keeps it out, and `vivac check` tells you
when an older tree is missing it, along with the command that un-commits what
already went in.

**Nesting one tree under another.** `init` refuses, lists the trees it found
below, and tells you how to move them. It refuses rather than picking, because
the two readings — *this is one product* and *these are two* — are both
plausible and only you know which is true. A folder whose name trips the
redaction guard is neither named nor counted — a path printed in an error
message is a path published, and so is how many of them there were.

**Deleting the folder that holds the tree.** The lanes survive, the history
does not. `relocate` exists so that moving a tree is a command rather than a
gamble.
