# The five pillars

**They govern by definition.** Every design decision is justified against them,
and if it contradicts them it does not get in. They are not aspirations: they
are rejection criteria.

## How they arbitrate between themselves

They will collide. When they do:

| Pillar | Power |
|---|---|
| **Security** | **veto**. It can kill an entire feature, with no negotiation |
| **Correctness** | **floor**. A thing is done properly or not at all; what it costs to build is never the argument |
| **Performance** | **budget**. It sets a ceiling the feature must respect in order to exist |
| **UX** | **burden of proof**. A reading surface has to say what a person learns from it that they were not going to learn. No answer, no surface |
| **DX** | **judge**. It decides between the options that cleared the other four |

Read in that order they ask five different questions: security asks whether
this may exist at all, correctness whether it is being done the right way
whatever that takes, performance what it is allowed to cost while it runs, UX
whether anybody learns anything from it, and DX what shape it takes. The first
two kill outright. Performance and UX kill by going unanswered, which is slower
and just as final.

A real collision, and why the order matters: semantic search wants an embedding
model. That is either a network call (slow, and it asks for a key) or a local
model (heavy). Security does not want keys; performance does not want network
on the write path. **Forced conclusion: the embedding never goes on the write
path, and the tool has to work whole without it.** No DX argument can reverse
that.

A second collision, settled on 2026-08-31 while the port was being written: the
model asked for each event's `actor` to be `git config user.email`. That is
personal data. **Security vetoed and the model was corrected**: the actor is an
opaque identifier generated at `init`.

A third, on 2026-09-03, and it is the one that shows the newest pillar doing
work. The web design listed five surfaces. Two of them -- a decisions board and a
list of open fronts -- are things `vivac tree` and `vivac open` already answer
well from a terminal, and neither could say what a person would learn from the
page that the command was not already telling them. **Both were cut, and not for
budget.** The one that survived first answers it in a sentence: the drawn
lineage is the only place in the product that shows the *shape* of the path
rather than its text.

---

## Pillar 1 — DX

The people who use this are developers, and one of them is not a person. It has
to be intuitive at a terminal and scriptable from a program.

*"And visually good: a well-designed interface, not a text dump"* used to be the
rest of this paragraph. It moved out on 2026-09-03 and became Pillar 4, because
sitting here it was an aspiration in a document whose first paragraph says it
holds none.

### Two audiences, and this is the design fork

| Who | What they do | What they need |
|---|---|---|
| **The agent** (executor) | writes: opens nodes, closes them, notes | **CLI**: quiet, scriptable, exit codes, parseable output |
| **The maintainer** (human) | reads: navigates, understands, decides | **the web interface**: the tree, the `why` path drawn, filters, navigation |

**A rule with teeth: everything the agent needs to do has to be doable from the
command line.** If a feature only exists in the interactive interface, an agent
cannot use it and the project loses half its users. The interface is never the
only road to anything, and it has no operations of its own — every one of them
is a command that already exists.

That rule used to name a TUI, and the reasoning is why the TUI is not being
built: maintaining two reading surfaces is exactly what the rule exists to
prevent, because each feature then gets built twice or lives in one of them.
There is one, and it is a page.

### Capture cannot cost more than losing the thread

This is the original thesis and it is still the DX criterion that decides
everything else. If recording a node costs more than a short command, it does
not get recorded, and with no record there is no tree.

Measured on 2026-08-30, and it is the reason this project exists in this shape:
`focus` and `pop` were called **9 times in 170 minutes** because they leaned on
the natural seams of the work (you cannot close a pitch without saying how it
went). In those same 170 minutes, a save operation that asked for a judgement
— "was this relevant?" — was called **0 times**, under a protocol declared
mandatory, because that judgement competes with the work and loses under load.

**Design corollary: operations hang off the seams of the work, never off a
judgement of relevance.**

### Harness compatibility

Vivac adds provenance and project context while preserving the harness's native
tools, messaging, delegation and session lifecycle. Uncertainty about context
preparation, delivery or freshness does not authorize disabling those features
or cancelling native work.

Vivac rejects invalid writes and withholds its own unsafe, incomplete or
misattributed context. An opening receipt describes preparation; it does not
prove that a model received or followed the current instructions. When delivery
cannot be established, report that limitation without claiming reception or
freshness or intercepting the harness's work. Native errors and permission
decisions remain the harness's own.

This narrows the delivery promise rather than weakening data protection. Secret
refusal, provenance integrity, recipient isolation and payload bounds still
apply to every operation Vivac controls.

### Visual rules

- **Meaning is never encoded in colour alone.** `[x]`, `[~]`, `*` and
  `<== FALSE CLOSE` read in black and white. Colour reinforces, it does not
  inform.
- Degrade without breaking: no colour when there is no tty, working over ssh,
  and in Windows Terminal as well as cmd.exe.
- No spinners and no animation on the agent's path.

---

## Pillar 2 — Performance

The server has to be **fast**. It stores and returns the data of an agentic AI,
which means it sits on the critical path of every turn: whatever it takes, the
user pays for by waiting.

### Budgets

**To be measured and corrected, not truths.** Measurements and their conditions
are recorded in [Performance](PERFORMANCE.md).

| Operation | Nominal latency target | Why |
|---|---|---|
| writing a node (`add`, `done`, `note`) | **p99 < 5 ms** | it sits on the critical path of the agent's turn |
| `why` over 10,000 nodes | **< 50 ms** | it is interactive reading; above that you feel it |
| `brief` / `open` / `tree`, counted in **open fronts** and not in nodes | **< 50 ms** | the same reading; what these three walk is the open part of the tree |
| text search | **< 100 ms** | same |
| semantic search | off the critical path | see the arbitration above |
| explicitly retaining a selected supported delivery | **p99 < 500 ms at 1 MiB; < 2 s at 10 MiB** | a requested file operation, outside ordinary writes and hooks |

### Latency tolerance and repeatability

These latency figures are nominal targets. Acceptance uses an initial **10%
tolerance band** for measurement variability: a 50 ms target has a 55 ms band
and a 5 ms target a 5.5 ms band. A result within that band is reported as within
tolerance, not rewritten as meeting the nominal target.

An isolated result above the band is a warning to investigate. It does not
block integration on its own. A performance rejection requires an above-band
result reproduced in at least two independent series for the same operation
and fixture shape under comparable, declared controls. Keep every series and
sample, including the failures; do not average percentiles, subtract waiting
time or discard unfavorable runs to obtain a pass. State the nominal target,
observed result, tolerance and repeatability separately.

This is an acceptance policy for measured latency, not a runtime deadline that
aborts an operation a few milliseconds late. It does not apply tolerance to
security checks, input or expansion bounds, work counters, size limits or
memory ceilings. Those remain hard guards. A repeated latency rejection also
does not permit shortened inspection, partial context or reduced correctness.

### Model-facing instructions

Use the shortest clear product-owned instructions that preserve their purpose,
authorization and safety. Budget startup protocols, tool metadata and loaded
skills separately; label token estimates and distinguish them from actual
harness usage. Do not shorten stored project knowledge or native prompts to meet
those budgets. Regression checks must preserve the operation contracts.

### Retention profiles

Local file and static-bundle retention accepts at most 100 MiB per complete
revision, including its manifest. The existing 1 MiB and 10 MiB latency ceilings
remain unchanged. Above 10 MiB, the p99 ceiling is 0.2 seconds per MiB: less than
10 seconds at 50 MiB and less than 20 seconds at 100 MiB. These are explicit
retention operations outside session hooks and ordinary writes; their receipts
still meet the ordinary write budget. Native inspection and transformation
profiles retain their separate 10 MiB size, work and memory bounds until accredited
at larger sizes. Supported inspected profiles are a UTF-8 file, a complete static frontend
bundle, and a complete frontend application with one explicitly selected
SQLite database retained as a standalone database through a fresh logical export.
SQLite source profiles are explicit: the default refuses auxiliary files; the
read-only WAL profile requires existing database, WAL and SHM files and holds
native locks without writing or checkpointing them. WAL and SHM are source
inputs, never retained members. The complete data input, including the WAL and
product runtime, also stays within 10 MiB; SHM is used only for coordination.
WAL source encoding is checked through SQLite's locked logical view. A physical
main-file header with an unset encoding is accepted only when that view is UTF-8.
This does not permit generic binary capture or retaining raw WAL files.
An explicitly reviewed web-media bundle may additionally retain supported PNG
and MP4 members. Its automatic inspection covers supported structure and
accessible textual metadata; under the default strict policy, a person must review the exact visual and audible
content before capture. This profile does not imply automated image or speech
inspection and does not enable native application projects.
PNG inspection additionally limits the sum of expanded scanlines, including
filter bytes, to 32 MiB per complete revision. Compressed size alone does not
bound inspection work; an exceeded expansion budget rejects the whole delivery.
H.264 inspection additionally limits a complete revision to 8,192 video samples
and 16,384 sample NAL units. Counters are shared across media members; excessive work
rejects the complete revision rather than shortening inspection.
For a SQLite application whose fixed product runtime already exceeds 1 MiB,
measure the smallest complete revision and a complete revision containing the
runtime plus 1 MiB of other content, including the manifest. Both retain the
nominal 500 ms p99 target; 10 MiB complete revisions retain the two-second
ceiling. Runtime bytes are never discounted from delivery size.
Artifact operations use at most 2 MiB of auxiliary memory, including SQLite's
native heap, caches and adapters as well as Rust allocations, and excluding the
already loaded tree and bounded response metadata. Inspection is never shortened
to meet a budget: unsupported input or an exceeded inspection bound is refused.
An embedded compressed runtime representation and its decoder also count toward
that auxiliary-memory ceiling; materialization streams into the revision rather
than allocating the complete program body.
The receipt append still follows the ordinary write budget; copying and checking
file bytes happen before acquiring the tree's write lock. Measurements must name
the Rust build, filesystem, fixture and sample count; earlier Python probes do
not demonstrate compliance.

**The third row used to be half of the second, and it counted the wrong
thing.** The ceiling read *`why` / `tree` over 10,000 nodes*, and what `brief`,
`open` and `tree` cost is not governed by how many nodes a tree holds but by
how many of them are still open. Measured at one size, over the resident
server: `open` answers in 4.4 ms with a hundred and seventy fronts open, and in
27.4 with three and a half thousand — six times the work out of the same ten
thousand nodes. A ceiling stated against a variable that does not move the cost
cannot be enforced, and cannot even be checked: *is `open` over budget?* had no
answer here, and that it had none is the whole defect.

**The variable was already written down, one section below.** Storage names the
two queries that matter as *ancestors of a node* and *open descendants of a
node*. The first is `why`, and it holds flat across both shapes — 2.9 ms either
way — because a lineage is bounded by depth rather than by how much is open.
The second is the other three. The document knew which two shapes exist and set
its ceiling against neither.

**`brief` and `open` were not in this table at all**, which was an omission and
not a decision: the `Why` column says interactive reading, `brief` opens every
session, and a read does not escape the ceiling by never having been typed in
here.

**This row said "missed today" for a few hours on 2026-09-08, and the
retraction belongs here rather than in a changelog.** It was written on the
numbers the `README` was publishing, and those came off a fixture whose
generator exists nowhere any more — so they cannot be re-run, and neither can
the miss. Rebuilt from scratch and measured on a bench that can be run again,
no read misses this ceiling at ten thousand nodes in either shape. What that
buys is not *the ceiling is safe*: it is that the earlier miss was never
checkable, and neither is its absence against it. Writing a miss into the
document that arbitrates, on a number nobody could reproduce, is the same
defect as the ceiling this row exists to fix.

**And a miss, if one comes back, does not pick its own remedy.** Three and a
half thousand open fronts is a number no list answers at any speed, so whether
that surface should exist in that shape is UX's question, asked separately, and
it can also kill. `open` was rewritten on that argument and never on this one.

### Storage

An append-only log, folded in memory, with a derived index beside it. `events`
is the source of truth and the one file a command may never lose; `index` is a
binary snapshot of a fold that already happened, and **deleting it changes no
output, only how long the next command takes**. That asymmetry is the whole
rule, and it is what separates an index from a second copy of the truth: the
moment the index holds something the log does not, it has stopped being an
index.

- Indexes are thought out from the model, not bolted on when they hurt: the
  queries that matter are *ancestors of a node* and *open descendants of a
  node*, and both are recursive. Measure with a real tree, not with ten toy
  nodes.
- Semantic search stays off the write path and is **always optional**: the
  product has to be complete without it. That is the arbitration above, not a
  storage choice.

**This section used to say SQLite, and the measurement said otherwise.** The
reversal belongs here rather than in a changelog, because this is the document
a rejection cites for its authority, and a document that only records the
rejections it got right is worth less than one that records all of them. The
trigger was real: a log folded on every call held the write budget into the
low thousands of nodes and went over at ten thousand. What the trigger never
settled was the remedy. Measured against the log it already had, SQLite came
out dominated on every axis, and asked for a C compiler, seventeen more crates
and three times the build in exchange. The same measurement found where the
cost actually sits -- not in where the bytes live, but in a node owning its
strings, so that folding allocates one per field -- and no storage engine
fixes that.

The binary does link SQLite now, `libsqlite3-sys` with its bundled C source,
because custody of SQLite applications (Pillar 3) has to open a delivered
database to inspect it, and again to verify a revision it kept. That pays the C
compiler and the crates for a different need. It does not reopen the log's
choice, which rested on the measurement and still does.

### What the budget forbids

- **No network on the write path.** Ever. `push` is the binary writing to a
  file, and nothing in that path waits on anything.
- **No `fsync` on the log.** Forcing each append to disk was measured
  before it was refused. On the spinning disk where this project's trees
  live, it took a write from 1 ms to 21 ms at the median. On Linux it took
  the 99th percentile from 2 ms to between 15 and 62. On an NVMe drive it
  cost 0.6 ms, so the price is set by the disk, not by the system, and a
  budget that holds only on some disks does not hold. Forcing only the
  stops was refused as well. A stop describes a working copy that sits on
  the same disk, unforced, and a tree that survived a power cut the working
  copy did not would claim work the disk no longer has.

  What a power cut can take is the last seconds the system had not written
  yet, the same seconds it takes from every other file you had open. The
  tree opens with whatever a cut leaves behind. A line that is torn, zeroed
  or unreadable is skipped and counted, and `check` names it. The files
  written rarely and whole, `config` and the lane file among them, are
  forced to disk before they replace the old ones, because they sit far
  from the write budget and an empty one would lock the tree.

**And one correction, which belongs here because this is the document a
rejection cites for its authority.** *"No daemon on the local path"* used to sit
in this list. It does not belong to the pillar: startup latency is a real cost,
but keeping a process alive or not is a scope and sequencing choice, and quoting
a pillar to end that argument borrows authority the claim never had.

There is still no daemon, and now for a better reason than a budget: the session
hooks are the binary reading a local file, so nothing needs one. An interface
somebody starts by hand, which listens on the loopback address and dies when
they close it, is not a daemon and does not touch this budget. Listening on the
loopback address is also not phoning home — that one belongs to the security
pillar, it is absolute, and it is untouched.

---

## Pillar 3 — Security

This stores the decisions of a development that is very probably private. **The
tree is a map of where a system is weak and not yet fixed.**

### Hard guards

- **Keys and secrets never enter the provenance tree.** A redaction guard at write time: known
  prefixes (`sqa_`, `squ_`, `ghp_`, `sk-`, `AKIA`, PEM headers), random-looking
  strings, a value assigned to the name of a credential (`REDIS_PASSWORD=…`,
  `password: …`), and a random-looking value a few words after one. In doubt,
  refuse the write and say why; never store in silence.
- **The user's personal data never enters the provenance tree.** No email, no name, no home path.
- **File contents never enter the provenance tree.** Only paths, references and prose about
  what was decided. It is the strongest guard of all because it bounds the blast
  radius of a leak to "what was being worked on", never to "what the code is".
  A write that opens a fenced code block is refused. The fence is the whole rule
  on purpose: there is no `--force` to fall back on, so a rule can only afford to
  have no false positives, and a fence is the writer stating outright that what
  follows is not prose. A paste with no fence gets through, and that is the price
  of having no escape hatch.
  Native agent prompt transfer stays outside the provenance log: custody records
  a project file reference and its digest, while adapters preserve the prompt
  between native configuration files. It never stores the prompt in the tree.
  Sensitive values are refused before transfer; fenced examples are allowed in
  native prompts, not in log prose.
  Selected artifact deliveries may retain local revision files in a separate
  project store. The tree records identities, producer references, sizes and
  digests, never the delivered bytes or extracted fragments. Retention must
  inspect supported content for sensitive values before storing it, refuse
  unsupported formats and structures, and stay outside ordinary tree writes and session hooks.
  Copies are excluded from Git by default and are never uploaded automatically.
  For the explicit reviewed-media profile, automatic inspection covers supported
  structure and accessible textual metadata. Prior human review covers the exact
  visual and audible content. The declaration is bound to the member digests; it
  is caller attestation, not proof of a person's identity or approval of the work.
  In the default strict policy, unknown structures and recognized sensitive
  metadata are refused even when a review is declared. A changed member requires
  a new review. Media review alone never authorizes generic binary custody or
  bypasses an automatic refusal.
  A retained revision is not an approval, a filesystem snapshot or a backup of
  the disk. Human review names the exact retained revision. Secret and personal
  data guards still apply to the provenance log without exception.
  A project may explicitly enable `allow_insecure_artifacts`, disabled by
  default, to retain sensitive or unreviewed content in supported artifact profiles in
  the separate local artifact store. The revision records the policy used,
  detected sensitivity, inspection coverage and outstanding review without
  recording sensitive values or extracted fragments in the provenance log.
  Missing inspection is recorded as unknown or uninspected, never as proof that
  content is safe. Disabling the setting governs new captures; it does not make
  earlier revisions unreadable or erase their recorded risk. This exception
  never disables path authority, source identity, integrity checks, atomic
  publication, resource bounds or preview isolation. Custody does not promise a
  new format or authorize uploading its bytes. UTF-8, supported structures and
  bounded inspection remain mandatory under either policy.
  A product-supplied program component requires a reviewed, immutable catalog
  compiled into vivac, with a fixed identity, size, digest, license and supply
  recipe. Capture materializes only the product's own bytes. Artifact-controlled
  files, including an author-supplied copy of that program, keep their complete
  input guards; caller-provided paths, hashes or origin labels cannot establish
  trust. Adding a catalog entry is a product-code dependency change under these
  pillars. Each revision retains the complete component and notices, counts
  them in its limits, and verifies its actual bytes against the historical
  catalog before use or recovery. Updating vivac never substitutes a newer
  program into an old revision. Unknown components and modified bytes are
  refused without downloading or falling back to another program.
  A database delivery declares its logical-export transformation before
  inspection. All schema definitions, names, values and relevant internal
  metadata must undergo full inspection within the supported profile before a fresh
  database is built; unsupported structures reject the complete revision.
  Sensitive-value refusal follows the recorded capture policy. Raw
  page copying does not establish that deleted sensitive data is absent.
  Source and retained digests identify their different bytes; extracted data
  and SQL never enter the provenance log.
- **No telemetry.** The binary does not phone home. Ever.

  Phoning home is the binary reaching the network on its own account: to
  report, to count, to check for a version nobody asked about. An install the
  person asks for, is shown before it happens and confirms is not that.
  `vivac update` names the exact command or address first, waits for a yes
  typed at a terminal, and leaves the network to the system's own tools --
  `cargo`, or `curl` and `tar` -- so updating carries no network code of its
  own. With no terminal there is no yes to give, and it installs nothing.

  Team synchronization is not phoning home either, provided all of this holds.
  The only destination is the server of an organization the person explicitly
  joined. Joining shows what will travel, with a literal example, before
  anything does. The person can see at any time exactly what was sent. Shared
  content travels encrypted to keys the server does not hold; what the server
  reads is the declared envelope of opaque identifiers, times and node kinds.
  Activity counts travel only when the organization's policy enables them,
  and carry no text, paths or queries. A machine that joined no organization
  makes no network request at all.

### Sensitive-data incidents

Prevention does not establish that historical data is safe. If prohibited data
has persisted, revoking an exposed credential and stopping further disclosure
take priority over continuing to use that tree. Closing or abandoning a node
does not remove its events. A backup is not a sanitized history.

Ordinary writes remain append-only. Any future sanitation operation must be
explicit maintenance: preserve the restricted source, prepare a separately
identified successor in a new private destination, record the transformation
without the removed values, and publish only a complete verified result. It
must not silently rewrite the authority in place or claim to erase earlier
copies. Authorized sensitive artifact custody is a separate policy, not by
itself a provenance incident. See the current response guidance and future
acceptance contract in [Sensitive-data incidents](INCIDENT-RESPONSE.md).

### Local recovery copies

An explicitly requested local backup may copy the authoritative tree and the
committed artifact revisions and managed native agent files that it references.
Those bytes stay outside the provenance log. A backup is a private, versioned
recovery package, never another active tree or an automatic upload. It excludes
the machine registry, credentials, harness settings, caches and uncommitted files.
Recorded artifact inspection policies remain part of the recovered history;
copying a revision does not turn unknown inspection into approval.

Backup creation and recovery publish only a complete, verified new destination.
They never replace an existing destination. Recovery refuses a known live tree
with the same identity and requires an explicit declaration that its previous
authority has been retired. That declaration does not establish distributed
ownership or detect copies on other machines. Verification does not activate a
tree, reconfigure a harness or run a retained program.
New backup and recovery destinations stay outside existing Git working trees;
their private preparations are ignored before any payload is written.

These are explicit maintenance operations, outside ordinary writes and hooks.
Payloads stream through bounded buffers; manifests, file counts and total bytes
have explicit limits and an exceeded limit refuses the complete operation.
No inspection or member is silently omitted to fit a limit.

### Encryption

- **Local**: optional encryption at rest.
- **Cloud / team collaboration**: encryption is **mandatory**, and the question
  to answer before writing a line of that part is **who holds the key**. If the
  server holds it, that is not privacy, it is a promise.
- Identity for team mode: an opaque identifier, never an email or a name.

Device signing credentials stay outside the provenance log, artifact custody
and ordinary recovery packages. Explicit creation uses a new private store and
a supported operating-system protection backend; unsupported protection
refuses instead of writing a plaintext key. These credentials establish neither
membership nor human approval. Their recovery and revocation are distinct from
the lifecycle of content decryption keys.

### Shared authority

Future team collaboration must distinguish local capture from shared admission.
Saving work or a proposal remains local and never waits for the network.
It does not grant access, activate a shared rule or claim that another client
received the work. Membership and governance transitions require explicit
authority, an exact reviewed revision and a current shared admission check.
The remote may coordinate those transitions without becoming the source of
the local work history or receiving content decryption keys. Offline clients
report the authority revision they know; they cannot assert global freshness.
See the [shared authority contract](TEAM-AUTHORITY.md) for the future protocol
boundaries and acceptance cases. This does not expose a team or cloud command.

---

## Pillar 4 — UX

Added on 2026-09-03, when the web became the thing being built. It is not new
ground: it is one sentence that had been sitting inside the DX pillar, and that
sentence had never rejected anything.

DX is the contract with a developer and with a program: a command that scripts,
an exit code, output that parses, capture that costs less than losing the thread.
UX is the other half and its subject is different: **a person looking at a
screen, who does not yet know what to ask.**

### What it costs when it fails, measured

On 2026-09-02 I learned in a single day about three decisions that had been
written down for days. Nothing had been lost. The tree held them, the
documents held them, and none of it had reached me. What I said that day was
*"we should know it at the same time"*.

That is not a memory failure and it is not a capture failure -- both of those
worked exactly as designed. It is the thing this pillar exists to prevent: **the
gap between what a system holds and what a person has actually seen.**

The CLI answers well when you know what to ask. Until now, nothing in the product
answered the other thing.

### The burden of proof

> **Every reading surface has to say, in one sentence, what a person learns from
> it that they were not going to learn.** The sentence is written before the
> surface is built and it goes on the node. No sentence, no surface.

**"Were not going to learn" covers what was already written and was not going to
be read.** That is the whole failure this pillar came out of: nothing was
missing, and it still did not arrive. Availability is not arrival. So a surface
that carries information the product already holds, and lands it in a glance
where the text needed a scroll and a memory of what came before, has answered the
question honestly. What has not answered it is a surface whose entire case is
that it is more comfortable.

It points the restrictive way: it cuts surfaces, it never licences them. A page
that shows what a command already says is not a second way to read, it is a
second place to keep current -- which is the argument that killed the TUI,
arriving from the other side.

### How it is checked

This is the one pillar whose criterion is not a test, and pretending otherwise
would be worse than saying it plainly. A suite can prove a page renders, that its
numbers are right and that nothing leaked. It cannot prove somebody found out in
time.

So the check is the failure that created the pillar, turned into a question:
**did you learn it while it still mattered?** It is asked of a person, and a "no"
is a finding like any other.

### What it does not get to do

- **It does not touch the security pillar.** A page that would show more is not
  an argument against a veto.
- **It does not soften anything of DX's.** Meaning is still never encoded in
  colour alone, and everything the agent needs is still doable from the command
  line. Those exist so that nobody is locked out, and a better-looking screen is
  not a reason to lock somebody out.
- **It is not a licence to build more.** It is a burden of proof, which means the
  default answer is no.

---

## Pillar 5 — Correctness over cost

Added on 2026-11-23. It had stood since September as a rejection criterion
beside the pillars; the team platform made it one of them, because that is
where the cheap version tempts most: a server that reads content because
encrypting is work, a replaced credential because recovering one properly
is work.

**The right way to do a thing does not depend on what it costs.** Expense is not
an argument for a bypass, a shortcut or a special case. If something is worth
doing it is done properly; if it is not worth doing it is not done. Those are
the only two answers, and "the cheap version, for now" is not a third.

The cost it refuses as an argument is the cost of building it: effort, time,
the size of the change. What a feature may cost while it runs is the
performance budget's question, and the two do not compete. This pillar
sharpens the budget instead of softening it. A budget kills a feature whole;
it never licences a degraded one. What the pillar forbids is the outcome
where something half exists because doing it right looked expensive.

It is not a licence to build more. Scope is decided elsewhere and ruthlessly:
"do we need this at all?" stays wide open, and dropping a requirement is always
available. What is not available is keeping the requirement and meeting it
badly.

"That would take too long", "that is a lot of work" and "we can fix it later"
are not reasons, and a design that rests on one of them does not get in.
