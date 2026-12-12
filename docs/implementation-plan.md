# Moon library implementation plan

For a fresh checkout, the next experiment and remaining release checks, see the
[developer handoff](../HANDOFF.md).

**12 December 2026.** The schema-28 candidate adds
[daily model reservations and lower-volume discovery](vault-capacity.md). Under
the 14-day synthetic workload, all 28 current links were reachable and the queue
drained by the last input day. Keep deployment on hold until the intended host
route is tested on fresh ambiguous material with a verified usage budget.

**Earlier schema-27 qualification.** The schema-27 candidate adds rotating
citation checks and correction recovery to the
[automatic workflow](learning.md#automatic-learning-and-graph-maintenance). The
bilingual evaluation separates model decisions, stored outcomes and reader
permissions. The first expanded reasoning trial met the link, update and privacy
thresholds. The Apple system model failed the link check. Keep mandatory review
for the automatic preset. The [shared history trial](vault-history.md) recovered
all 24 delayed corrections and all 24 links under a fixed review budget. A
six-request native Astra trial passed one case. Production cost and longer
real-model trials remain open. [Judgement results](vault-judgement.md) ·
[Retrieval measurements](performance.md)

**Status on 10 December 2026.** Milestone 1 is complete for the isolated
OpenClaw 2026.12.5 Gateway. The [host baseline](vault-host-baseline.md) records
which routes support public lookup and why private lookup and automatic capture
remain gated on those routes. The candidate now supports private recall in an
owner’s authenticated Control UI draft on a single-user Gateway.
[Private recall](vault-writes.md#recall-in-a-personal-draft)

Milestone 2 public search and exact reads pass their functional tests on
OpenClaw 2026.12.7. The vault also met its local ordinary-turn latency budgets
in three 60-pair trials and a repeat of the original mixed workload. Milestone 3
adds scoped agent writes and recoverable L1 intake in schema 22. Milestone 4
adds reviewed links, backlinks and nightly L2 review in schema 23. Milestone 5
adds opt-in weekly organisation and scoped change history in schema 24.
Milestone 6 adds scoped offline audit bundles and weekly receipt provenance in
schema 25. See the [qualification results](vault-qualification.md) for supported
workflows and the remaining field-evaluation boundary. Passive capture on
unverified routes stays gated. The baseline is Moon 2.9.5, schema 21, at
`10e13d4`. Use the [master plan](master-plan.md) for product decisions and the
[architecture](architecture.md) for storage, authority and host boundaries.
Milestones 1–6 build and qualify the vault. Maintain compatibility and fix
regressions in the selectable Moon context engine throughout this work. Its
enhancement review follows vault acceptance.

## 1. Establish the host contract and baseline

In an isolated OpenClaw profile, trace an ordinary turn and a known-history
question with Moon disabled and with the 2.9.5 Moon engine selected. Use the
same model, harness, conversation fixtures and corpus. Record the memory-slot
settings so differences in native memory can be accounted for. Measure time to
first visible output, final delivery, Moon model calls and answer quality.
Establish the baseline variation and an acceptable regression margin before
testing the candidate.

Prototype ordinary plugin tools with OpenClaw's built-in engine selected. Verify
tool availability and current-invocation and audience checks on each intended
route. In a separate capture experiment, determine how to recover the accepted
user event, original audience and confirmed assistant delivery after a restart.
The active engine owns `commitTurn`. An event hook can wake a worker, but it
does not provide a durable delivery receipt by itself.
[Host tool contract](https://docs.openclaw.ai/plugins/tool-plugins) ·
[Session hooks](https://docs.openclaw.ai/plugins/hooks/prompt-and-session)

**Exit evidence.** Across 160 measured turns the released engine planned recall
on every ordinary question and returned the correct record and citation on all
40 saved-decision questions. With the built-in engine and a prototype tool, the
agent retrieved an explicit publication and an ordinary reply succeeded with the
vault executable unavailable. Private and withdrawn records stayed out of tool
results. Restart and duplicate tests recovered stable transcript IDs. A failed
send and a successful send with no delivery mirror both left an authored reply
without a receipt. Later room membership could not establish the original
audience. The route matrix records public lookup, private lookup, user capture
and delivered replies separately.
[Measurements and reproduction](vault-host-baseline.md)

## 2. Ship a read-only library adapter

The development adapter registers `moon_search` and `moon_read` independently of
both OpenClaw slots. Search returns up to five public excerpts. Read checks that
the cited publication and revision are still available before returning the full
wording. SQLite enforces the public collection in addition to the host's V2
invocation and audience guards. A profile using the built-in engine loads the
tools without subscribing to Moon's turn hooks or starting a capture worker.
[Tool contract and reproduction](public-vault.md)

Project sources, topics and private memories need independently verified reader
grants before their wording, history or review details can enter these tools.
The optional engine continues to use its existing admission and delivery path.

**Public acceptance.** On the stock Gateway, the agent opened the exact record
behind a search excerpt and returned its citation. A private question produced
an empty result. Ordinary chat made zero Moon process calls even with the vault
disconnected. In a profile with native memory enabled, each provider retrieved
its own fixture.
[Gateway acceptance and reproduction](public-vault.md#gateway-acceptance)

**Local timing acceptance.** With the public tools available and the built-in
engine selected, the largest added p95 across the three ordinary trials was 22.4
ms for first text and 21.2 ms for final receipt. Repeating the original mixed
workload added 52.7 ms and 40.0 ms respectively, within the same 100 ms budget.
[Investigation and retest](public-vault.md#investigation-of-the-334-ms-result)

**Further qualification.** Measure spontaneous tool selection and answer quality
with a real model. Exercise live DM, shared-room and client routing before
qualifying those paths. Any future private tool result also needs tests for a
revoked grant, changed destination and replay in another turn. Treat disclosure
of titles, counts and snippets as a privacy failure.

## 3. Add agent writes and recoverable learning intake

Expose a scoped `moon_write` for explicit saves and corrections. Return the
committed record, revision and citation. Require the expected head for an edit
and make retries idempotent. Retain speaker, owners and the evidence for what
was said. A generated paraphrase cannot become an original user quotation.

On routes proven in milestone 1, capture eligible turns even when the answering
agent never consulted Moon. Commit accepted evidence, its deduplication key and
a pending L1 job atomically. Preserve separate proof for a delivered assistant
reply. Run extraction and embedding after the evidence commit, independently of
reply delivery. Reuse the existing store and lease patterns. Exclude tool
traffic and Moon's own maintenance runs from fresh user evidence.

**Exit evidence.** Race two edits against the same revision. Retry a save and
restart before and after intake commit. Verify one durable effect, a recoverable
job, a truthful receipt and availability of the old revision for audit. A failed
assistant send cannot enter delivered history. Provider failure leaves pending
work visible while ordinary chat continues.

**Implementation and acceptance.** The candidate implements a private,
explicitly authorised write and compare-and-set correction in a personally
authenticated chat. A retry returns its original receipt. The vault-only worker
recovers admitted L1 evidence independently of reply delivery. Tests cover
concurrent corrections, rolled-back writes, a lost acknowledgement, failed model
calls, expired leases and duplicate job completion. The host completion ledger
lacks original reader snapshots for passive library-mode capture. No automatic
capture route is enabled under the built-in engine.
[Write contract and verification](vault-writes.md)

## 4. Automate links and nightly review

Extend existing claims, citations and topic dependencies only where needed,
using numbered transactional migrations. Store one model-judged relationship
with a type, versioned endpoints, basis and review disposition. Derive its
backlink from that record. L1 handles straightforward links. Nightly L2 rechecks
complex candidates and contradictions against original evidence. For eligible
external sources and topics, add an independent reviewer of the exact proposal
and evidence. Reuse the proposal-hash, generation and freshness checks in
`src/source_learning.rs` and `src/topics.rs`.

**Exit evidence.** A supported finding can reach recall without a human click.
An inferred connection is labelled in the returned result and in the answer.
Test a spurious similarity, a contradiction, a qualified correction, quoted
third-party speech and repetition of Moon's own conclusion. Verify both
directions of each link, endpoint permissions, transitive invalidation and stale
review rejection. Replay the nightly occurrence across a restart and a
daylight-saving transition without duplicate changes.

**Development implementation.** Schema 23 stores revision-bound judgements and
durable review receipts. The vault-only worker runs straightforward L1 linking
and independently reviews nightly L2 proposals. `moon_links` exposes current
public connections in both directions. The isolated Gateway qualification covers
a deferred conflict, an attributed answer, and independent acceptance of an
enrolled external source. [Workflow and verification](vault-links.md)

## 5. Give Moon a weekly organisation review

Extend the L2 service with a weekly occurrence and its own time, batch and
model-call limits. Review changed records and affected neighbours first, then
rotate through a bounded sample of older material. Give the model operations to
create, rename, merge or split categories and revise topic explanations. Commit
each related set against its expected revisions with a reason, original support
and an inspectable change history. Retain aliases or mappings so existing
references survive reorganisation.

**Exit evidence.** Seed two duplicate categories, one overbroad topic and two
similarly named but unrelated subjects. Compare the agent's ability to find the
right originals before and after regrouping, on both the target questions and an
unchanged control set. Re-run a stable collection and observe zero accepted
edits. Interrupt midway, resume once, stop at the configured budget and show any
backlog. A generated summary cannot use itself, directly or through other
summaries, as independent support.

**Development implementation.** The stock Gateway rehearsal checks a merge, a
split and exact public reads before and after the scheduled review. It recovers
all four expected originals across three questions, preserves the old reference
and applies zero further changes on restart. Store tests cover topic refinement
against inherited originals, stale evidence, lease replay and budget exhaustion.
[Weekly workflow and reproduction](vault-weekly.md)

## 6. Deliver offline audit and qualify the vault

Build the export on a consistent SQLite read snapshot. An authorised operator
selects a scope and writes a portable bundle for download or local offline
analysis. Use a versioned JSON manifest and machine-readable records for
revisions, links, change reasons, review receipts and permitted evidence.
Include time, scope, omission policy, record counts and file digests. Apply the
same permissions to evidence, historical records and relationship endpoints.
Capture the audit fields as part of the writes in milestones 3–5. The exporter
can be developed against fixtures while those milestones are underway.

**Exit evidence.** Using only the bundle, a reviewer can trace a sampled claim
to its evidence, reconstruct a correction and a category change, identify a
labelled inference and see an unresolved disagreement. Verify integrity and
scope with concurrent writes, withdrawn or purged support and two owners'
fixtures. Store the output locally with owner-only access. Routine maintenance
runs independently of an auditor's monthly visit.

Repeat the paired trials from milestone 1 with the candidate as a third arm.
Include fresh and warm sessions, English and Chinese questions, corrections,
private and shared destinations, and a busy maintenance worker. Report ordinary
turn and explicit lookup p50/p95 separately, first visible and final delivery
times, tool-use misses, correct abstentions, evidence-backed answers and model
calls. Measure local retrieval on representative 1k and 10k corpora separately
from chat timing. Use the [quality protocol](memory-improvement-plan.md) and
[performance methodology](performance.md) for their respective measurements.

Rehearse migration and restore in temporary homes with the existing schema-21
data shapes, including pending jobs and legacy ownership. Test the old binary
with its matching pre-migration backup. On the new release, switch the same
profile from the built-in engine to Moon and back with a learning job pending.
Verify identical record IDs, citations and permissions, one accepted turn record
and one job completion across a retry. Check the existing engine's recall still
works. Document the supported routes, switching, rollback, queue lag and budget
use. Update the agent skill, installer guidance and release notes together when
the features ship. Recommend vault-on-demand for new profiles once retrieval,
ordinary-turn latency, privacy, learning, offline audit and recovery pass their
checks. Existing profiles keep their engine selection on upgrade.

The Moon 2.10.0 updater preserves the built-in engine and the selected memory
provider across signed updates and rollback. Its checks compare the effective
Gateway slots with the original profile. The 2.9.5 updater still requires
`contextEngine=moon` and `memory=none` for its own update path.
[Version-specific guidance](updating.md#choose-the-upgrade-path)

**Development acceptance.** Use vault on demand for new development profiles.
The scoped export, retry, privacy, retrieval, ordinary-turn latency and restore
checks passed in isolated homes. The operator can verify an archive without Moon
storage. Its offline reader links corrections, evidence, relationship judgements
and weekly revisions. Production rollout and field evaluation are separate
decisions. [Audit workflow](vault-audit.md) ·
[Final vault checks](vault-qualification.md)

## After vault acceptance

Review where the optional engine supplied a useful memory the answering agent
missed, and where an automatic lookup added delay or irrelevant context. Compare
the existing engine and on-demand access using the same proven vault, questions,
model and reader permissions. Record missed decisions, irrelevant insertions,
time to first visible reply and model calls or tokens. Use those results to
decide whether an engine change is worth building and what it would need to
improve. Keeping the current optional engine is a valid outcome.
