# When each command runs

`vivac` on its own lists the commands, and [Using it](USAGE.md) groups them by
who runs them. Neither can tell you **when**. A list of commands has no place
for the moment in the work each one belongs to, and that moment is what this
page is: the seams of a first session, in the order you meet them, and who
acts at each.

Capture hangs off the **seams** of the work — starting something, settling a
choice, being given a norm, telling you what was found, being told *not
now*, finishing — and
never off a judgement that something matters enough to write down. A seam
happens whether or not anybody is thinking about the tree, which is what
keeps writing to it cheaper than losing the thread.

Most of the moments below are the agent's. The page is written for you
anyway: the agent already gets its own version of it, and you are the one
who notices when it skips one.

---

## Once, before anything — you

```sh
vivac init
vivac setup claude-code
```

In the folder you open your agent in. That is everything you run to start.
With the harness set up once for your user (`--user`), `vivac init` alone is.
[The README](../README.md#getting-started) walks it, folder by folder, and
[Setting it up](SETUP.md) says what each one writes.

---

## The session opens — nobody

A hook hands the agent the **brief**: where work was left, what governs that
point, what not to touch. It ends with the seams, one line each with the
tool for it, and that block is printed by the binary, so it cannot fall
behind the version you have installed. A harness may hand the tools over by
name only, to be loaded before their first use, so the block says how; the
commands come last, for an agent that has no tools. It arrives again after a compaction,
which is when whatever the agent was told earlier has just been thrown away.
While the tree is still empty, the brief also tells the agent that the tree
does not yet hold what the project knows, and names the skill that
[brings it in](MIGRATING.md) once you say yes.

You see none of it and nothing is asked of you. `vivac brief` shows you what
it read.

---

## While the work goes on — the agent

| The moment, as you see it in the conversation | What goes in the tree |
|---|---|
| It starts on something, or you ask for something new | a node, opened under the one it continues, after looking whether the tree already holds it. It may look in your other projects too; what it brings from one, it names, and shows you before using it |
| A choice gets made, by you or with you | a decision, with what was turned down — when it is made, not at the end |
| You set a norm for the work from now on: *always*, *never*, *let's make it a rule* | a constraint, with your words. At the root when it holds for all the work, so every brief hands it to the agent; under a node, only while the work is inside it. It stays a constraint when you call it a rule: a rule in vivac is a line a pillar draws, read when work is checked, and it reaches no session on its own |
| It tells you something it found | a finding, one for each thing, as it tells you. `add` files it closed, as a record, unless it asks for something: then it takes `--pending` |
| You say *not now*, *later*, *leave that* | the node, parked with your words; the next brief lists it under **DO NOT TOUCH NOW**, so the next session does not pick it up |
| You say *not now, but check back on the 14th* | the same park, with `--until` naming the day; the brief keeps it under DO NOT TOUCH NOW until then and moves it to **BACK FROM PARKED** on its own, without anyone asking |
| Something changes where git cannot see it: CI settings, a tracker, a cloud console | a note on the node it belongs to. The tree is the only record that change will ever have. A note never carries a finding, a choice or something left to do: those are nodes, so they show up as what they are |
| The work is done | the node closes with its outcome, and so does the one it returns to, if that settles it too. The close, like a decision, lists the findings still open that were born under it or that it names, so one the work settled on the way gets closed then and not weeks later |

The agent does all of it over [MCP](SETUP.md#mcp), which is what the brief
teaches, or from the command line. Both write the same events; only the tools
fit the [write budget](SETUP.md#why-the-writes-are-here-at-all).

### Where it slipped, and what changed

Measured over seven real sessions on 0.14.2, across two harnesses, nearly
every seam fired on its own nearly every time. Two things did not hold.
**The finding the agent told you was the one it left out**: in five of the
seven it reported something new and wrote none of it, above all when what it
reported came out of a document it had just read. And in a long session
**the seams faded**, because they reached the agent when the session opened
and not in the turn where the work happened. In one session the agent spent
thirteen minutes on real changes — build definitions edited outside git,
commits in three repositories, a decision turned around — and wrote nothing
until the person asked whether it was recording any of it.

0.15.1 answered both. The seam for findings now names its moment, *as you
tell the person*, and a hook puts one line in front of the agent once it has
worked ten minutes, its own time and not yours, without writing anything
([Setting it up](SETUP.md#what-it-writes-and-where) says how it counts).
Checked in a real session that ran past those ten minutes: the line arrived,
the agent wrote back everything it had let pass, and it went on writing at
its seams afterwards.

A third slip showed up later, on a front one agent worked across four days.
It never stopped writing, but for its last day everything went in as notes
on a single node: twenty-six in a row, with six findings, three decisions
and two things still to do inside them, none of which any list would ever
show as what it was. The seams said that work the tree already holds goes
under its node, and that read as *in its notes*. 0.17.17 says instead that
what turns up while working on something is a node under it, and that a note
never carries a finding, a choice or something left to do. And when a node
collects eight notes in a row with nothing filed under it, the answer to the
eighth says so and says how to file one, once every eight.
Measured on this project's own tree first, where a node gets one note at a
time in the median and seven at the 99th percentile, so it seldom fires on
work that is going well.

A fourth was in how the agent wrote, not when. It wrote every seam, through
the shell. Asked why, it gave three reasons: its harness had handed it the
tools by name only, to be loaded before use; the brief showed it commands;
and a shell let it chain a dozen writes into one call. It paid for that once,
in a dollar sign the shell read as a variable. Starting the command line
costs more than the whole budget for a write, so 0.17.22 turns the seams
round: each one names its tool, the block says how to load them, and the
commands are one closing line. An answer that comes back through a tool
names tools too, where it used to name commands.

A fifth was in the kind of node it wrote. Told *let's make it a rule: all
code in English*, an agent filed a decision under the task it happened to be
on, because the seams sent every choice of the person's to `decide` and its
description counted a limit they set as one. Asked why it was not a rule, it
agreed and made it one, which only reaches a session when somebody asks for
the rules. A norm for the work from then on now has a row of its own, and
both tools say it is a constraint, even when it is called a rule.

### If it slips anyway

No hook reads the conversation. Deciding what in it was worth keeping would be
a judgement, and capture never waits on one. So between two of those lines
the one who notices a skipped seam is you, and a sentence brings it back:

| After | Say |
|---|---|
| it reports something | *Is that in the tree?* |
| you have chosen | *Write that down as a decision.* |
| you set a norm | *That is a constraint for every session.* |
| you put something off | *Not now. Park it.* |
| it keeps adding notes to one node | *Is any of that a finding or a decision?* |
| a long stretch of work | *Are you recording this in vivac?* |

---

## Something turns out false — you

A premise you built on is refuted, and everything on top of it still reads as
valid. Mark it the moment you find out, not when you get round to tidying:

```sh
vivac flag 7 suspect --why "profiled again: the time is in I/O"
```

The node keeps its state, and the brief lists it under **FLAGGED** while
the work is near it, until the mark comes off; `vivac flagged` lists every
mark in the tree. When you are sure it is wrong, abandoning it and rescuing
what outlived it is [its own section](USAGE.md#when-a-premise-turns-out-false).

Both are yours. The agent will tell you it found the premise false, and that
is a finding; marking and discarding reshape the tree rather than record work,
so they are not among its tools over MCP.

---

## Something will not hold forever — you

Some records are true today and will not stay true: a workaround until an
upstream fix ships, a limit measured on this year's hardware. You usually know
when to look again the moment you write them down. Give the mark that day:

```sh
vivac flag 12 review --why "does 2.0 ship the upstream fix?" --on 2027-01-15
```

It sleeps until then. On that day the brief lists it under **DUE FOR
REVIEW**, wherever it sits in the tree, with the decisions made below it,
since those are what go stale with it. `--off` takes the mark away once you
have looked.

---

## You stop for the day — either of you

Every turn leaves an automatic stop if the tree changed, so nothing depends on
the session closing cleanly. A stop with a name is for the moment you would
otherwise leave yourself a note: the end of the day, a handover, the minute
before something risky.

```sh
vivac save "before touching the adapter" --next "extract the validator"
```

The label is optional: left out, vivac writes one from what you opened and
closed since the last stop you made. Its answer also tells you what is not
committed or not pushed yet, and nothing when everything is. When a while
goes by with no stop that says what comes next, closing something reminds
you, once every 25 changes.

What goes after `--next` is what the next brief says you were about to do.
Leave it out and the brief says nothing is waiting, rather than reaching
back for an older stop's intent. `pop` takes the same `--next`: its outcome
is what was finished, and it is never read back as what comes next.
When automatic stops have landed since, the brief names the stop that said
it and how long before the last stop it was said, so an intent that
several hours of work went past reads as old:
`v12, 14 h earlier, was about to: extract the validator`.

---

## You come back — you

Days later, a new session, or somebody asking why a thing is the way it is.
That is the moment the reads are for, and the agent's session already opened
with the first of them. [The loop](../README.md#the-loop) names the four you
will reach for.

**Check the first handoff before relying on it.** Start a fresh session without
the previous conversation. Read `vivac brief` for the focus and saved next step.
Ask the agent to show what is finished, what comes next,
why a decision was made and which alternative was rejected, what must not
change, and what was deferred. Have it cite the tree; if an answer exists only
in the old conversation, capture it before continuing. Passing application
tests and generating setup files do not prove that this knowledge was recorded.
Codex still needs the [trust and hook approvals](SETUP.md#codex) described
by setup; generated configuration alone does not prove the agent received it.

---

Every flag, and every command with no moment of its own, is left out on
purpose: `vivac` on its own lists them, and that list is the one that cannot
go stale.
