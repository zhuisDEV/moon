# Moon architecture

The [master plan](master-plan.md) defines Moon's role. The first section below
describes the Moon 2.10.0 vault and its offline audit export. The
[2.9.5 reference](#moon-295-reference) describes the previous signed release.
Delivery gates are in the [implementation plan](implementation-plan.md).

## Memory library architecture

```mermaid
flowchart LR
    A["OpenClaw answering agent"] -->|ordinary turn| R["Reply"]
    A -->|lookup or explicit edit| T["Audience-checked Moon tools"]
    T <--> V["Shared vault API"]
    C["Moon context engine (opt-in)"] <-->|audience-checked recall| V
    C -->|selected context| A
    V <--> D[("Moon SQLite")]
    T -->|cited result or write receipt| A
    C -->|verified accepted turns| D
    S["Approved sources and topic definitions"] -->|enrolled work| D
    D -->|eligible work| W["L1 after intake · L2 nightly and weekly"]
    W -->|validated revisions| D
    D -->|changed records| G["Scoped term index and reviewed neighbours"]
    G -->|candidate pairs| W
    D -->|current links and evidence| V
    D -->|authorised snapshot| E["Offline audit"]
```

### Foreground access

OpenClaw and its selected harness own the conversation lifecycle. The Moon
2.10.0 adapter registers ordinary agent tools independently of the
context-engine and memory slots. In the recommended vault setup, OpenClaw's
built-in `legacy` engine preserves its original transcript pipeline and remains
the documented default. It passes messages to the host's normal context
preparation and delegates compaction. Older detail may be compressed and the
engine itself provides no cross-session knowledge search. The memory plugin is a
separate choice.
[OpenClaw context engine](https://docs.openclaw.ai/concepts/context-engine#the-legacy-engine)

Milestone 1 exercised ordinary tool calls on a real stock Gateway with this
engine. Explicit public records were readable. The tested routes lacked proof of
private readers, and the recovery probe could not reconstruct the original
audience after a room changed. These limits govern the first read-only adapter.
[Host baseline and route decisions](vault-host-baseline.md)

The first implementation runs a lexical search over eligible public
publications. Each bounded excerpt carries a reference with a random publication
identifier and a digest bound to its publication URI, kind and wording. An exact
read checks the public audience, current publication status and revision in one
SQLite snapshot. The returned fields are the public wording, kind and citation.
Enabling the plugin under the built-in engine registers the public tools. The
optional writer resolves an explicit user action from the current personal chat.
The optional private tools resolve the reader from a personally authenticated
Control UI draft on a dedicated single-user Gateway. They open current,
evidence-backed memory heads under that reader’s authority.
[Private tool contract](vault-writes.md#recall-in-a-personal-draft)

An explicitly enabled learning service can drain already-admitted L1 work under
the built-in engine. [Public vault contract](public-vault.md)

With the built-in engine selected, an ordinary reply requires no Moon recall
planner, selector, database query or learning call before delivery. On a lookup
the agent gets a small set of permitted matches and can open an exact revision,
follow a relationship or inspect why a claim changed. Each result carries its
status, attribution, qualifications and citations. On an explicit save or
correction, the agent gets a receipt only after a durable write. Edits name the
expected revision and preserve the original evidence.

A profile can instead select the Moon context engine to retrieve evidence
automatically before a reply. OpenClaw selects one context engine for the turn.
The optional engine uses its existing audience-checked recall path on the same
vault. The agent can also search public wording and open the resulting
publication reference with the ordinary tools. Changing only the engine
selection preserves record identities, revision history and pending jobs in the
same database. Setting `automaticRecall: false` keeps admission and delivery
checks with this engine while skipping automatic pre-reply retrieval.
[Automatic learning and graph maintenance](learning.md#automatic-learning-and-graph-maintenance)

The adapter takes the host's verified invocation and memory audience, checks
they are still current across awaited work, and verifies the speaker and actual
destination readers. A host conversation selector alone does not establish who
can read a Discord room. Operator-scoped sources and topics require an explicit
grant before chat tools may disclose them. A record ID, model-supplied scope or
category name grants no access. Enforce the audience before searching, opening a
result, following a backlink or admitting a write. Recheck it before disclosing
private text and at delivery. Tool transcripts, follow-up turns, compaction and
rerouted replies must preserve the same boundary. A route that cannot prove it
can keep private results within their audience may serve explicit public records
only. The local administrative CLI stays outside the chat tool surface.
[Moon audience rules](memory-privacy.md)

### Durable intake and model work

The Moon engine gets the accepted turn and a retry identity in `commitTurn`.
That callback belongs to the selected engine. An observation such as `agent_end`
can be missed, and a completed model response alone cannot prove that an
assistant message was delivered. Library-mode capture therefore needs a
host-supported way to recover an accepted turn with its original sender and
audience. A confirmed reply also needs its own delivery evidence and readers.
Prove this per supported route before enabling automatic capture there. When the
Moon engine is selected, route its durable turn callback to the same intake. Use
one capture path per accepted turn and one scheduler per vault so switching
engines cannot double-record evidence or run learning twice.
[OpenClaw turn contract](https://docs.openclaw.ai/concepts/context-engine)

With the Moon engine and the memory slot set to `none`, a personal WebChat turn
can arrive without a native memory audience or current-input fields. Before the
reply, Moon uses the active hook's run ID to open the exact `chat.send` user
event. The registered, unmerged human session creator, external user provenance,
active transcript entry and direct sender must agree. If the host supplies an
input projection, both the ID and text must match. Moon rechecks the receipt and
principal before binding. This authorises sender-only intake, never private
reply context. A missing or expired grant on a different route cannot use this
path. The engine still requires the matching accepted turn before it records
evidence.

Rust records scrubbed evidence, the unique intake key and its pending job in one
transaction. Only advance the recovery cursor after a durable commit. Duplicate
and out-of-order notifications must be safe. A missed event causes catch-up or a
visible coverage gap. Model work runs outside the write transaction and never
holds up an unrelated reply. A small service in the adapter wakes the existing
worker machinery. SQLite owns the leases, retries and local-time occurrence
keys, including across restart or clock changes. Apply per-run work and
model-call limits and yield to interactive retrieval.

Schema 22 implements explicit agent writes and leased L1 intake. The writer
checks the expected head under an immediate SQLite transaction and commits the
revision, citation and receipt together. Evidence designated for an explicit
write stays outside automatic L1 and L2 selection. Engine-mode accepted input
and the ordinary writer use a common evidence identity for supported explicit
instructions. A vault-only worker can recover admitted work across engine
selection or Gateway restart. Automatic vault-mode intake still requires durable
proof of original readers on each route.
[Write and recovery contract](vault-writes.md)

### Relationships, review and invalidation

Keep the current distinction between original evidence, an attributed claim and
a derived topic. The released store already links evidence, superseding
revisions and topic inputs. The library extends this to model-judged
relationships and categories. Give relationships typed, revision-bound endpoints
and record what supports the relationship itself. For example, a model can judge
that a claim qualifies another claim. Store that judgement once and query either
direction for links and backlinks. Revalidate both endpoints, their support and
the caller's access, including for titles, snippets and counts.

L1 proposes obvious links close to intake. Nightly L2 considers wider evidence,
corrections and competing accounts. Weekly L2 works on changed categories,
topics and their dependants, with bounded revisits of older material. A rename
preserves the category ID. A split or merge retains a revision and mappings from
the previous organisation. Filing two claims together establishes no agreement
between their authors.

Moon may automatically use supported findings. It preserves the difference
between a source's words, an inference and an unresolved disagreement all the
way to the answer. For source claims and topic proposals that need separate
review, an authorised model reviewer checks the exact proposal and original
premises in a separate invocation. Rust binds the decision to the proposal hash
and input revisions, checks scope, eligibility and freshness, and commits the
changes together. A proposer cannot approve its own output. The existing
operator review remains available for investigation or correction.

Derived knowledge forms a traceable dependency chain. Semantic links may be
reciprocal. Evidentiary dependencies may not be circular. Recursion can refine
wording, grouping or explanation only while it improves the result against the
originals. An unchanged proposal is a no-op. Correction, expiry, withdrawal or
loss of access must exclude affected results immediately, even with the worker
offline. Preserve authorised history and honour deletion across derived copies.

Schema 23 introduced this relationship model. A pair belongs to one scope.
Durable leases separate model calls from database transactions. The reviewer
sees the saved proposal, its hash and current originals in a fresh, tool-free
invocation. Read-time checks hide stale results even while the worker is
stopped. [Implemented review and public traversal](vault-links.md)

Schema 24 adds weekly occurrence budgets, leased attempts and review receipts.
SQLite retains category revisions, member versions, original locators and
successor references. Topic refinements pass through the existing topic compiler
in the same transaction as related category edits. The proposer and reviewer run
in separate tool-free contexts. A replay or an unchanged interpretation adds no
revision. Public browsing checks current eligibility for the alias, successor
and original evidence. [Weekly workflow and verification](vault-weekly.md)

### Schema 28 background model accounting

SQLite stores aggregate calls and fallback reservations by local date and work
class. A worker preparation checks the applicable ceiling inside the same
immediate transaction that acquires its lease. A failed reservation leaves the
job available. Fallback dispatch uses a new transaction before the next model
route. Weekly fallback already has its own lease. There is no refund after an
interruption. Each date uses the L2 timezone at reservation time, independently
of the occurrence keys used to select evidence.

The [daily limits](learning.md#daily-model-reservations) apply to the matching
adapter. Foreground work, direct operator commands and provider-internal
attempts are outside this accounting. The ledger contains no evidence, job
identifiers or identities. The [continuous workload](vault-capacity.md) compares
the original discovery policy with the lower-volume policy used by workers with
daily limits.

### Incremental knowledge graph in schemas 26 and 27

SQLite records changes to documents, citations, support and reviewed edges in a
separate queue keyed by document. Repeated changes coalesce. The graph consumes
the same change notifications as weekly organisation even when the weekly
schedule is off. Migration queues existing candidates without resetting review
decisions or leases. A pass takes up to four recent and four oldest changes.
Every fourth L1 claim goes to the oldest ready pair. Nightly review finishes
admitted work first. The first of every four new slots goes to the oldest
eligible pair. Other slots favour strong matches within the same previous review
date. A job still has to meet the nightly cutoff.

The worker indexes up to 48 scoped term hashes per current record. Shared
English stems, Chinese bigrams and uncommon alphanumeric codes nominate
potential matches. Each term contributes at most 32 peers. An extra posting
detects saturation. Saturated ordinary terms can refine a nomination that has
another signal. Distinct single identifiers reduce lexical priority while
preserving priority from the graph. Previous peers of a correction, nearby
records and paths of two reviewed links can also nominate pairs. Each changed
record proposes at most six pairs per visit. The same unordered pair and
revision hash has a single job. A hash collision or a path through a third
record cannot establish a relationship. An idle scan rotates through older
versions and samples at most two distant peers per version. This bounds
speculative work and can miss a link with no common signal. When a pass starts
with at least 128 L1 pairs or 32 nightly pairs pending, Moon pauses both nearby
and distant sampling. It keeps indexing changes and checking actual matches,
corrections and graph paths. This describes the original policy, retained for
unmetered work. Workers with daily reservations use a narrower
[discovery policy](vault-links.md#how-the-graph-forms) and pause sampling at 24
L1 or eight nightly pairs.

The automatic preset sets `learning.l1.require_link_review`. The CLI reopens the
operator’s configuration on submission. The stricter of the policy at worker
start and the policy at submission applies. A valid L1 proposal is stored with
its fingerprint for independent nightly review. Nothing can traverse it until
the reviewer accepts it against the matching originals. A comparable name can
fool an extractor even when both quotations are exact. The second judgement can
still make mistakes. Existing configurations keep their original fast path for
simple explicit links unless they opt in.

Schema 27 adds a rotating audit to graph discovery. At most once per minute, one
transaction checks up to eight stored edges and advances a persisted cursor.
Each pass fixes its upper row ID at the start so new links cannot starve older
evidence. The audit uses the same projection as reads. A missing endpoint may
have a current successor in its own scope. The worker can nominate that pair
once against its current revisions. It never transfers the old verdict. If
citations no longer resolve on an unchanged pair, the original proposal must
still match the saved fingerprint before a separate review can be queued.
Missing evidence stays hidden. Healthy links require no inference calls.

A pending review checks the reconstructed proposal and its digest before
dispatch and on return. Malformed proposals become stale. An endpoint change can
nominate the current, compatible successors through the same scoped lookup as
the audit, including for a proposal with no published edge.
[Reproduction and limits](vault-history.md)

Search, weekly organisation and graph discovery share the same read-time
validation of both endpoint versions and exact citation ranges. Automatic
neighbourhoods inspect up to eight links in each direction with priority for
unresolved disagreements. Public search adds up to two reviewed links per hit.
Automatic recall checks the requested audience again and uses only remaining
packet space for a single hop from the first three direct matches. A linked peer
supplies no transcript access. Two direct matches can retain a link label
without changing rank or their own history permissions. If both sides of an
unresolved disagreement reach the selector and it chooses both, the final prompt
budgets them together, including escaping. Explicit traversal remains available
when a larger neighbourhood matters.

SQLite may tokenise a whole Chinese sentence as one word. On a full-text miss, a
query of two or more Han characters can match a complete contiguous phrase in
the bounded, reader-visible fallback. Graph discovery also recognises an
identifier embedded in Han text such as `复查ZX91的记录`.

The source and topic worker rotates through explicitly enrolled scope queues. It
checks the current scope list before dispatch, fallback and submission. Each new
proposal goes through the existing independent nightly reviewer. Publication
remains a separate user action. See the [worker contract](vault-links.md) and
[local measurements](performance.md).

### Independent audit

The local operator selects one exact scope. One read-only SQLite snapshot
supplies the authorised memory, source, topic and graph projections. Every
declared record reference must resolve inside the bundle. The exporter stages
the authorised rows in a private directory, releases the read transaction and
writes a portable archive containing a manifest, JSON Lines files and a linked
HTML reader. It atomically publishes a new owner-only file. A second CLI command
verifies the archive offline. Chat tools have no export capability.

Schema 25 records which category and topic revisions were committed by each
weekly approval. A receipt is exposed only when its affected set can be
accounted for within the export. Earlier revisions keep their eligible history.
[Offline audit format and workflow](vault-audit.md)

## Moon 2.9.5 reference

Moon 2.9.5 uses schema 21. The following contracts describe the previous Rust
store and OpenClaw context-engine adapter. For operation, see
[Getting started](getting-started.md), [Updating](updating.md) and
[Performance](performance.md).

### Ownership boundary

- `moon.sqlite` is the canonical store for structured memory, chunks, indexes,
  embedding jobs, content-free context metrics, and runtime state.
- SQLite FTS5 provides lexical retrieval.
- `sqlite-vec` is compiled into the Rust binary and provides vector retrieval;
  there is no QMD, Node.js, Bun, MCP, or vector-server process.
- Raw imported transcripts and reference documents remain immutable evidence.
- Imported durable Markdown uses the `legacy-memory` source kind; canonical
  structured claims use `memory` and own a `memory_items` lifecycle row.
- Markdown memory views are exports, not a second writable source of truth.

Explicit source captures have immutable revisions and separate lifecycle rows.
An eligible capture atomically queues source extraction; it never becomes a
completed-session evidence record. Schema 10 stores leased jobs, pending review,
accepted verbatim statements and typed source support in the same database.
Accepted statements use the reserved `source_claim` document kind for indexes
and remain attributed references, separate from personal canonical memories.

### Memory lifecycle

Completed sessions are recorded as immutable, secret-scrubbed evidence.
Scrubbing also covers sensitive quoted keys in JSON embedded in prose or code
fences. Distillation creates a smaller canonical claim linked to an exact
evidence byte and line range. Repeated claims confirm the existing memory;
changed claims require explicit supersession. The old claim remains auditable
but is excluded from normal retrieval.

`distill-batch` commits all proposals in one SQLite transaction. A later invalid
quote or conflicting head rolls back earlier creations, confirmations and
supersessions, so a failed batch leaves no partial memory changes.

The OpenClaw main model selected for the turn decides whether saved facts or
original messages can answer the request. It can ask for clarification or skip
recall entirely. Moon intersects the requested sources with the verified
audience before retrieval. Up to three grounded searches share one result limit
and character budget. For a permitted historical question, a current claim can
carry dated originals and up to two linked earlier revisions. The same model
selects supporting record IDs. Moon validates those IDs and rechecks private
access before handing the chosen evidence to the answer. See
[the audience rules](memory-privacy.md).

Operator-scoped context can also include reviewed source claims and topics. Its
assembly selects pinned summaries and relevant active memories, dedupes chunk
hits by memory, attaches bounded citations, and fits the result to an explicit
character budget. A bounded pinned-summary quota reserves capacity for
query-relevant recall. Remaining capacity can contain deduplicated document
excerpts with source and byte citations. These references remain separate from
reviewed canonical memories. Memory, evidence, and references are rendered as
untrusted data rather than agent instructions.

The adapter delivers the selected chat records through an explicitly permitted
`before_prompt_build` hook on current OpenClaw hosts, so native-owned model
routes can recall even when the host skips context-engine assembly. That mode
makes `assemble` a pass-through to avoid duplicate injection. Legacy assembly
can supply explicitly published records when the host calls it with a resolved
model route.

For an eligible completed chat turn, the adapter records the accepted human
message as immutable private evidence under its verified speaker and original
owners. A confirmed Discord reply has a separate delivery-time ownership
snapshot and can be recalled as assistant history. L1 interprets the human input
from a single turn. L2 can interpret a short human acceptance when Moon can link
it to the exact preceding, independently verified delivered proposal. L2 can
also reconcile several original messages from one scope and group the claims
affected by a correction. The models decide which facts follow from the evidence
and when an ambiguous reference needs review. The adapter verifies exact quotes
and proposal bounds. SQLite verifies scope, evidence, targets and freshness and
commits the accepted changes in a transaction.

A saved-fact retrieval records one local metric row for its searches, with mode,
latency, result counts, packet size/truncation, and optional injection/review
state. The schema intentionally has no query, prompt, response, recalled
content, source, scope, channel, session, credential, or arbitrary-error field.
Internal curator lookups are excluded so observation counts represent actual
context requests. A separate content-free event table records learning,
embedding, and compaction counts without turn or session identity.

See [how-it-works.md](how-it-works.md) for the operator workflows and examples.
Use [memory-improvement-plan.md](memory-improvement-plan.md) to evaluate recall,
correction, redundancy, packet density, and long-window behavior before changing
these contracts.

### Source learning lifecycle

The CLI exposes bounded prepare, submit, inspect and accept/reject operations.
The optional OpenClaw `moon_source_learn` tool invokes the configured L1 route
for one explicitly requested eligible source and submits proposals only. Host
owner and current-invocation checks apply before reads, model attempts, writes
and disclosure. Source text remains untrusted input. A model cannot grant its
own learning permission or accept its output.

Each proposed statement is a verbatim retained quote. Rust verifies exact UTF-8
ranges; an operator reviews its surrounding meaning before acceptance. Each
independent support covers the whole unchanged statement. Matching statements
can share supports without turning duplicate sources into confidence or truth.
Author statements, attributed user statements and generated statements remain
distinct. Reviewed topics consume these accepted statements and current topic
revisions under the separate [topic contract](topics.md); logical combinations
of partial support never become verbatim source claims.

Jobs use bounded attempts, retry delays and expiring leases with a new token per
attempt. Snapshot revision and lifecycle generation are rechecked
transactionally before submission and acceptance. Acceptance commits statements,
citations, indexes and job completion together. A lost worker leaves recoverable
queued or leased work; source changes cancel obsolete attempts and reviews.

Withdrawal invalidates source support immediately. Claims without remaining
support leave recall and embedding work in the same transaction; authoritative
support and expiry views also gate reads and embedding callbacks. Restoration is
an explicit generation-checked operation and can revive previously accepted,
still-current support. Lifecycle history retains reasons until explicit
deletion. Deletion previews fingerprint affected sources, statements, supports,
jobs and history; applying a stale plan fails. Independently supported
statements survive, including expired historical statements. Deleted content is
purged logically while a tombstone prevents accidental reimport. See
[source storage](source-storage.md) for the command contract and limits.

### Retrieval

Fresh reviewed topics use a bounded share of context: at most two topics, one
third of available reference slots and one quarter of the character budget.
Their compact Markdown renders complete typed statements and numbered exact
source-key/revision/byte pointers, deduplicating shared pointers across blocks.
Full premise quotations, provenance and input IDs remain in typed context JSON
and topic inspection. A topic that cannot fit is omitted whole; qualifications
are never trimmed. Ordinary evidence is retrieved separately so topic matches
cannot exhaust its candidate list.

Reference selection scores bounded candidates against meaningful query clauses,
with local inverse-document-frequency weighting to discount common project names
and boilerplate. Each clause must meet a lexical coverage floor; clauses are
balanced so a long Chinese clause cannot suppress a short English qualifier. The
exact normalised scope can establish its own collection name; another named
subject in an admitting query clause must occur in the evidence/title. Named
comparison fragments also require a second global topical match. This reference
matcher does not change personal-memory recall or correction matching. These
scores are ranking heuristics, not truth/confidence.

At most two strongly matched topics can contribute at most sixteen exact source
premises each. Every lookup rechecks the fresh topic and the same-scope valid
source revision, range and full statement. Selected original evidence is packed
before explanations; a topic can use remaining capacity or replace identical
factual evidence, but cannot shorten a selected source statement. Accepted
source claims are returned complete or omitted, even when a search matched a
later chunk. Identical source quotations are rendered once with all citation
metadata retained. Raw document excerpts and personal-memory citations retain
their existing bounded-excerpt behaviour. See the
[four-budget comparison](packet-selection.md) for measurements and limitations.

Lexical and vector retrieval produce independent ranked lists. Hybrid search
combines them with reciprocal-rank fusion, which avoids treating incomparable
BM25 and vector-distance values as though they shared one scale.

The vector provider runs `intfloat/multilingual-e5-small` locally through
FastEmbed and ONNX Runtime. Query and document paths are distinct, and
tokenizer-safe subsegments are pooled back to one vector per canonical chunk.
The OpenClaw adapter owns one private stdio child so the model remains warm.
There is no listening port, separately installed daemon, QMD process, or remote
embedding credential.

Lexical recall keeps FTS5 as the fast path. Shared normalization handles common
English inflections, and a bounded Damerau-Levenshtein fallback checks active
memories only when strict lexical retrieval is empty. Semantic retrieval covers
paraphrases and synonyms.

### Durability

The database uses WAL mode with `synchronous=FULL` on every writable connection,
foreign keys, bounded busy waits, transactional document replacement, content
hashes, and numbered schema migrations. Backup destination connections also set
`FULL` explicitly. The setting is connection-local and is reapplied on every
writer open; inspecting it through a separate connection does not measure the
writer's policy. A model or dimensionality change requires an explicit
re-embedding migration.

`FULL` requests the extra WAL sync at commit before reporting success.
Durability still depends on the operating system and storage honouring sync
requests; it does not replace backups or prove recovery from physical hardware
failure.

Evidence recording and canonical distillation use immediate single transactions.
Every changed canonical claim receives a new immutable revision identity. Schema
constraints allow only one active row per canonical key and reject supersession
cycles. Embedding workers claim expiring leases, prioritize active memories over
references, retry with bounded backoff, and lock the database model space before
local inference. Raw evidence is deliberately excluded from vectors.

The only unsafe boundary registers the statically linked SQLite vector extension
with SQLite. It is isolated in the store initialization path and covered by
database-open, vector-write, vector-query, migration, and backup tests.

`health` opens only an existing current-schema database and checks physical
integrity, foreign keys, canonical heads, supersession cycles, exact citation
ranges, FTS row consistency, failed/dead embedding jobs, and vector coverage for
active memories, references, and evidence. It never creates or migrates storage.

### Migration safety

Legacy import reads the old Moon root only. It never edits, truncates, or
deletes a legacy file. Cutover and deletion remain outside the Moon CLI.

### OpenClaw adapter

The OpenClaw adapter is a thin bridge loaded by OpenClaw. It invokes the Rust
binary for evidence writes, uses a private long-lived stdio child for local
embedding and hybrid retrieval, and uses OpenClaw's session-bound embedded
runner for selective distillation with explicit reasoning levels. It does not
introduce another installed service or package-manager runtime. It advertises
`ownsCompaction=false`, so the selected agent harness keeps its native automatic
transcript lifecycle. Moon delegates explicit compaction only when the runtime
identifies the stock OpenClaw harness. It safely declines the generic fallback
for Codex or unknown harnesses because the current fallback can produce an empty
summary for a populated Codex transcript. Production loads the adapter from
`~/.moon/openclaw-plugin`.

The same adapter may register `moon-local` through OpenClaw's narrower
compaction-provider interface. That provider owns only summary generation and
runs a configured model with thinking off in an isolated raw-model session.
OpenClaw retains safe tool-pair and turn boundaries, recent-tail preservation,
quality checks, transcript writes, checkpoints, rotation, and rollback. This
does not change `ownsCompaction=false` or give Moon direct transcript-mutation
authority.
