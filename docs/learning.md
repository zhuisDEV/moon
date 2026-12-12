# Session learning and reviewed source claims

## Automatic learning and graph maintenance

In Moon 2.10.0 the OpenClaw adapter runs one worker for the vault. It wakes at
startup and once a minute, skips overlapping runs and resumes leased work in
SQLite after a restart. The CLI alone starts no service.

### Prepare a rehearsal

Run `cargo build --locked` from this checkout and use the matching development
plugin. This example creates a new temporary database and a configuration. It
makes no model calls.

```sh
vault_home="$(mktemp -d)"
vault_moon="$PWD/target/debug/moon"
rehearse_moon() {
  "$vault_moon" --home "$vault_home" --database "$vault_home/state/moon.sqlite" --json "$@"
}
rehearse_moon init
rehearse_moon config init --automatic --auto-process-scope project:survey
rehearse_moon config validate
rehearse_moon learning status
rehearse_moon learning weekly-status
```

Omit `--auto-process-scope` for chat and graph maintenance alone. The flag can
be repeated for up to 16 distinct, exact source and topic scopes. It includes
eligible work already queued. Wildcards are rejected. Plain `config init` keeps
nightly and weekly review off. Neither form overwrites an existing file. For an
existing rehearsal home edit `moon.toml` in place, set `enabled = true` in each
of `[learning.l1]`, `[learning.l2]` and `[learning.weekly]`. Set
`require_link_review = true` in `[learning.l1]` to match the automatic preset.
Include all four [daily limits](#daily-model-reservations) to enable the same
attempt allowances and reduce speculative link comparisons. Omitting the section
keeps the older discovery policy and leaves daily attempts uncapped. Add
`auto_process_scopes = ["project:survey"]` under `[learning]` only if
authorised. Validate the resulting configuration.

Check route access, costs and data permissions **before** starting the worker.
The preset requests `openai/gpt-6-astra` with low effort for L1 and xhigh for
L2. Model calls can incur charges. A configured fallback can use a different
provider. Set the plugin's `moonPath` and `moonHome` to the absolute paths above
and `learningEnabled` to `true` in an isolated profile.

| Desired behaviour                                           | Profile settings                                                                                                                                                                                                      |
| ----------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Learn accepted turns and recall automatically               | Select Moon's context engine, permit conversation access and prompt injection and leave `automaticRecall` on.                                                                                                         |
| Learn accepted turns and look up knowledge on demand        | Use the same Moon engine and grants with `automaticRecall: false`. This skips the recall planner and selector. Audience checks and intake still run.                                                                  |
| Maintain the existing vault with OpenClaw's built-in engine | Keep `legacy` selected. Public tools, verified explicit writes, queued L1 work, links, source and topic processing and weekly review are available. New automatic turn intake and session L2 require the Moon engine. |

For the verified Discord route use the
[engine and hook settings](openclaw-canary.md#native-recall-compatibility) and
[audience rules](memory-privacy.md), including disabling native memory for
private DM recall. A transcript cannot reconstruct who could read a past turn.
Only the verified accepted turn can supply the original audience. Assistant
delivery has a separate check.

In a personal dashboard session with the Moon engine and the memory slot set to
`none`, the installed Gateway may omit the current prompt fields. Moon can
verify the exact active event against its registered human creator and sender.
Only the accepted user's words can enter that person's private queue. The reply
still has public-only recall. Incognito, shared-login, partial and mismatched
receipts cannot use this path.
[Run the bilingual graph pilot](vault-field-pilot.md#bilingual-graph-pilot)

### What runs automatically

1. An eligible accepted turn queues L1 extraction with its evidence. A pass can
   recover up to four L1 jobs. Explicit saves and corrections have their own
   receipts and bypass extraction.
2. For enrolled source and topic queues the worker attempts one queue per pass,
   rotating between scopes and job types. A [source import](source-storage.md)
   still needs `--allow-learning`. A [topic definition](topics.md) still needs
   approved inputs. New proposals go through independent nightly review of their
   exact hash and originals. Removing a scope stops new automatic proposals.
   Already submitted jobs retain their review permissions. An operator-only job
   stays operator-only.
3. New and changed records nominate [connections](vault-links.md) using terms,
   codes, previous links and neighbouring records within the same scope. Models
   judge the evidence. In the automatic preset, even straightforward L1
   proposals stay out of retrieval until a separate nightly L2 reviewer accepts
   the exact proposal against the originals. This adds a model call and uses the
   existing nightly pair budget. Omitted `require_link_review` defaults to
   false, preserving immediate eligibility for simple explicit links. When L1
   and required review are on, L2 must be enabled. Unresolved accounts stay
   separate. Corrections, expiry and withdrawals take effect at read time. A
   [rotating audit](vault-links.md#periodic-checks-and-repairs) also checks
   stored citations and nominates missed repairs. If an endpoint changes before
   review completes, the current pair can return for a new judgement. A damaged
   proposal becomes stale without blocking the rest of the queue.
4. Nightly L2 runs from 03:00 Australia/Sydney by default. It checks complex
   links and enrolled proposals and reconciles sessions when the Moon engine is
   selected. [Weekly review](vault-weekly.md) runs from Sunday 04:00, grouping
   records into categories and refining existing topics. The preset allows up to
   eight weekly model calls. The daily limits below also apply to the automatic
   preset.
5. Search shows current public links automatically. Pre-reply recall can use
   spare capacity for linked records after direct matches and requested history.
   Neither path publishes a private record.

Inspect `l1_jobs` and `relationship_jobs` in `learning status`, including
`pending_discovery` for changes waiting to be indexed and `audit` for progress
through stored links. Use `source learning status --scope project:survey`,
`topic status --scope project:survey` and `learning weekly-status` to
investigate held work. Stop the worker by setting the plugin's `learningEnabled`
to `false`. Retained evidence and pending work stay in the vault.

### Daily model reservations

`config init --automatic` writes the following four independent ceilings. Older
files and the plain starter leave this section out and keep the original worker
behaviour. To opt in on an existing development home, specify all four integers
in `moon.toml`. Each value accepts 0 through 10,000. A zero pauses model work in
that class. It does not withdraw evidence or disable other classes.

```toml
[learning.daily_calls]
intake = 64
links = 24
knowledge = 8
review = 32
```

| Class       | Automatic work                                                                  |
| ----------- | ------------------------------------------------------------------------------- |
| `intake`    | L1 on admitted human turns                                                      |
| `links`     | L1 relationship proposals                                                       |
| `knowledge` | Enrolled source extraction and topic compilation                                |
| `review`    | Session synthesis, nightly graph work, knowledge review and weekly organisation |

These defaults allow at most 128 background model reservations per vault per
calendar date in `learning.l2.timezone`. Each worker lease reserves one attempt
in SQLite. A fallback needs another reservation. Weekly retries already require
a new lease. A claim with no eligible work consumes nothing. A timeout, crash or
cancellation after a successful claim leaves its reservation spent. The existing
occurrence, retry and weekly limits also apply.

Run `learning status` to inspect `daily_calls` for the current date, zone,
limits, reservations, fallback counts and remaining capacity. The `fallbacks`
count covers extra routes within a lease and is included in `reserved`. Weekly
retries use their own leases and count only towards `reserved`. A repeated clock
hour shares one allowance. The day is evaluated at reservation time. An
in-flight job can finish after midnight. Changing the timezone can change which
date applies. A lower limit takes effect on the next claim without clearing
reservations. The worker rechecks the local configuration and uses the lower of
its starting limit and the current limit. A denied claim returns `daily_limit`
without spending a job attempt. Queued work remains eligible on later polls.
Discovery and citation checks can continue while model work waits.

These limits count attempts by a matching automatic worker. They exclude
explicit tools, manual commands, foreground replies, recall, compaction,
embeddings and any retries internal to a provider. The same evidence can be
eligible for both intake and later synthesis. To pause all automatic model work,
set all four values to zero or disable the plugin worker. This does not set a
token or billing limit. Check route and account costs separately.
[Continuous workload and replay](vault-capacity.md)

## Released session learning

L1 extracts small, cited memories after an eligible completed OpenClaw turn. L2
revisits unprocessed evidence in daily batches, compares it with related
memories and their original evidence, and proposes confirmations, corrections,
exact-content merges, or review items. L2 is disabled by default. The
[library design](master-plan.md#what-the-agents-do) extends these stages with
automatic links, independent review of supported findings and weekly
organisation. The worker has a separate opt-in
[weekly schedule, budget and review ledger](vault-weekly.md). The settings below
apply to the released behaviour.

Moon queues eligible L1 work in SQLite at intake. Provider failure leaves a
recoverable job and the original user evidence. A separate vault-only worker can
drain the queue with the built-in engine selected.
[Schema 22 intake and recovery](vault-writes.md#recover-unfinished-learning)

For first installation, use [getting started](getting-started.md). For an
existing runtime, use [updating](updating.md), including the skill refresh step.
This guide explains configuration and maintenance after installation. It covers
three distinct paths:

| Path                                  | Trigger                         | Review boundary                                                   |
| ------------------------------------- | ------------------------------- | ----------------------------------------------------------------- |
| Session L1                            | An eligible completed chat turn | Conservative automatic validation                                 |
| Session L2                            | Daily, only after you enable it | Supported actions can commit; uncertain cases remain review items |
| Source extraction and topic synthesis | Explicit tool or CLI invocation | A separate reviewer must accept the exact proposal hash           |

The session-learning commands require Moon 2.6.1 or newer. Upgrading does not
automatically enable daily synthesis. For a source checkout, run
`cargo build --locked` and use `./target/debug/moon` in place of `moon` in the
isolated examples below.

The source-learning workflow is separate: eligible immutable source captures
create durable jobs, and explicitly reviewed verbatim claims can later join
recall. It is accessed through `source learning` and `source claims` and does
not run on the L1/L2 scheduler. See the source workflow below and
[source storage](source-storage.md) for its schema-10 contract.

See the [vault relationship workflow](vault-links.md) for background L1 linking,
nightly L2 arbitration and independent review of enrolled source and topic
proposals. The released engine workflow follows below.

## Configure the two stages independently

Moon reads `<selected-home>/moon.toml`; the normal runtime path is
`~/.moon/moon.toml`. The file sits outside versioned release directories and
survives a runtime update. The adapter reloads it for each newly recorded turn
and scheduler tick. A running attempt keeps the settings it started with.

Create and inspect a starter in an isolated home:

```bash
learning_home="$(mktemp -d /tmp/moon-learning.XXXXXX)"
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" --json config init
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" --json config show
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" --json config validate
```

`config init` creates an owner-only file and refuses to overwrite an existing
path. None of these commands creates or migrates a database. `show` returns
`path`, `present`, and the parsed `learning` settings, with absolute prompt
paths. Optional unset fields appear as JSON `null`; they are not TOML null
values. `validate` also checks that the IANA timezone exists and that custom
prompt files are readable, regular UTF-8 files of at most 64 KiB. It makes no
model request and cannot prove account access or model quality.

The starter selects Astra with different effort for each stage:

```toml
[learning]
observation_ttl_hours = 24

[learning.l1]
enabled = true
model = "openai/gpt-6-astra"
reasoning = "low"
timeout_ms = 120000
max_output_tokens = 8192
# fallback_model = "provider/model"
# fallback_reasoning = "low"
# fallback_enabled = false
# prompt_file = "prompts/l1-distill.md"

[learning.l2]
enabled = false
model = "openai/gpt-6-astra"
reasoning = "xhigh"
timeout_ms = 600000
max_output_tokens = 32768
daily_at = "03:00"
timezone = "Australia/Sydney"
batch_size = 32
max_batches_per_day = 8
max_actions = 16
max_input_chars = 64000
# fallback_model = "provider/model"
# fallback_reasoning = "high"
# fallback_enabled = false
# prompt_file = "prompts/l2-synth.md"
```

Both stages accept independent `model`, `reasoning`, `fallback_model`,
`fallback_reasoning`, `fallback_enabled`, `timeout_ms`, `max_output_tokens`, and
`prompt_file` settings. Models use OpenClaw's `provider/model` form. Unset model
and reasoning settings inherit the existing plugin/OpenClaw route; an unset
fallback inherits its first configured fallback. Set `fallback_enabled=false` to
disable fallback for that stage. A fallback identical to the primary is not
called twice.

With no `moon.toml`, L1 stays enabled with the existing model routing and L2
stays disabled. Valid inherited Astra effort is preserved; if an inherited
effort such as `off` is unsupported by Astra, the adapter uses `low` for L1 and
`xhigh` for L2. Explicit Astra settings accept `low`, `medium`, `high`, `xhigh`,
`max`, or `ultra` in the native Codex route; `off`, `minimal`, and `adaptive`
are rejected. Other providers still need to support the selected effort
themselves. Use `low`, not `light`, for the lighter Astra effort.

On native Codex, each detached learning attempt passes OpenClaw the selected
model's advertised reasoning efforts. A retry on the fallback uses that model's
own capability and the stage's `fallback_reasoning`. The learning receipt keeps
`execution.observed.reasoning` at `null` when the host supplies no observation.

Setting only `learning.l1.enabled=false` preserves evidence recording and allows
L2 to process it later. OpenClaw's plugin-level `learningEnabled=false` disables
both evidence recording and L2. Compaction continues to use its separate
`compactionModel` and `compactionReasoning` settings.

The TOML schema rejects unknown fields, wrong types, and out-of-range values. It
accepts no credentials or arbitrary provider options. The entire file is limited
to 64 KiB.

| Setting                   | Default when unset          | Allowed range            |
| ------------------------- | --------------------------- | ------------------------ |
| `observation_ttl_hours`   | 24                          | 1–8,760 hours            |
| L1 `timeout_ms`           | inherited, normally 120,000 | 1,000–1,800,000          |
| L2 `timeout_ms`           | 900,000                     | 1,000–1,800,000          |
| L1/L2 `max_output_tokens` | 4,096 / 16,384              | 128–131,072              |
| L2 `batch_size`           | 32                          | 1–128 evidence records   |
| L2 `max_batches_per_day`  | 8                           | 1–64                     |
| L2 `max_actions`          | 16                          | 1–32                     |
| L2 `max_input_chars`      | 64,000                      | 1,024–2,097,152          |
| L2 `daily_at`             | `03:00`                     | `00:00`–`23:59`          |
| L2 `timezone`             | `Australia/Sydney`          | recognised IANA timezone |

`max_input_chars` bounds the prepared evidence/memory JSON packet, not the
complete model prompt; fixed instructions and optional prompt files add to it.
Moon enforces input, timeout, action, batch, and attempt limits. In the native
Codex plugin inspected with OpenClaw 2026.9.4, `max_output_tokens` is only a
request and is ignored by that backend. It is not an enforced output-token or
subscription-usage cap. A timeout does not establish an exact token budget.

## Prompts and native Codex authentication

Built-in prompts give each stage its task, evidence rules, output schema, and
conservative selection criteria. A `prompt_file` adds owner guidance; it does
not replace the fixed instructions or validation. Relative paths resolve against
the directory containing `moon.toml`. Prompt contents are not printed by
`config show`, and invalid prompt errors do not echo their contents.

Useful additional guidance can name priorities, for example “Prefer explicit
user corrections and keep changing service status temporary.” It should not
instruct the model to weaken citation, freshness, or review requirements.
Conversation text, retrieved memories, and quoted instructions remain untrusted
evidence. Exact quotes and deterministic checks reduce some errors; they do not
prove semantic truth or resolve every ambiguous contradiction.

### Learning from a short acceptance

L1 can save an independently stated fact or preference. L2 can interpret a short
answer such as “Okay” when the prior assistant message contains a specific
standing proposal. Moon checks that both messages belong to the same verified
speaker and owners, that they are adjacent in the same host transcript, and that
Discord delivered the proposal before the human responded. A queued response,
missing receipt, older capture without adjacency metadata, or changed owner set
supplies no such evidence. L2 can defer an ambiguous acceptance even when all
the receipts match.

The L2 action cites the complete responding human text and the delivered
proposal using `prior_reply: {message_id, quote}`. Moon validates and saves the
pair together. The assistant remains the author of the proposal. Current bounds
are 512 UTF-8 bytes for the responding original including its role prefix, 2,048
bytes for the proposal and a maximum 24-hour interval.

Moon delegates model calls to OpenClaw. In the verified native Codex setup,
OpenClaw's Codex plugin owns the `openai` provider and uses the app's Codex
binary with `homeScope: "user"` and the existing user `CODEX_HOME`
authentication. Moon does not need an API key, create another login, read the
OAuth file, or copy credentials. Selecting another provider uses that provider's
OpenClaw route. Do not assume a different OpenClaw installation maps providers
identically.

Each model attempt has a fresh owner-preserving
`agent:<owner>:internal-session-effects:incognito-<id>` key and detached
OpenClaw persistence. Native Codex recognises that key as ephemeral. Helpers do
not reuse the conversation transcript, and their tool route is disabled.
Conflicting or ambiguous agent ownership fails instead of selecting a different
agent silently. Primary and fallback attempts use separate identities.

In OpenClaw 2026.9.7, a non-empty `streamParams` object counts as a transport
override and makes native Codex ineligible. Sending the advisory
`max_output_tokens` hint this way can redirect a working native helper onto a
host route with no compatible authentication. Moon consults the host's runtime
policy when available and omits that hint for explicit native runtimes or
implicit OpenAI routing. Explicit stock OpenClaw and ordinary non-OpenAI routes
retain it. The selected model, reasoning, timeout, tool restrictions, and
incognito identity remain unchanged; native output tokens are not capped by this
setting. A working chat or direct Codex probe does not validate a fresh OpenClaw
learning-helper route.

OpenClaw 2026.9.4 retains completed native incognito subscriptions until its
Codex client shuts down. Moon does not close that shared client after each
helper because it can also own unrelated user threads. Ephemeral persistence
does not mean immediate removal from gateway memory; long-running native memory
usage needs separate measurement.

See [the canary guide](openclaw-canary.md#native-codex-route-check) for the
account/model discovery tool and the separate, opt-in two-turn native smoke
test. A successful constant-response probe verifies routing and effort support;
it does not measure memory accuracy or representative synthesis performance.

## Evidence, corrections, and freshness

For verified chat audiences, Moon commits the accepted human message as
immutable private evidence before L1 starts. Assistant replies and tool results
are excluded. See [public and private memory](memory-privacy.md). OpenClaw
retries storage failures. L1 model failures do not erase evidence; an enabled L2
can later revisit it. The default L1 limit is three proposals per eligible turn,
adjustable through the existing `learningMaxMemories` plugin setting.

L1 and L2 use the speaker's words to decide when a preference applies. “Could
you put this answer in a table?” stays in the original turn. “I find tables
helpful for comparing travel options” supports a preference for that task.
“Tables are my preferred format for comparisons in general” supports a broader
claim from a single message. When L2 revisits a preference whose cited originals
only support a narrower request, it can flag the claim for review. Recall then
marks the claim as unresolved.

With L1 enabled, short messages now reach the model without a correction
keyword. Greeting-only turns are skipped. This can increase model calls on busy
accounts. L1 judges a correction using the current human turn and related active
memories from the same scope. When the current turn cannot support the whole
change, L1 leaves the originals for L2. L2 receives selected evidence, related
claims and the original evidence behind those claims. Each L2 action must cite
at least one selected record and quote exact text from its prepared snapshot. A
quote shorter than eight characters must match the entire speaker reply, contain
a letter or number and identify a unique passage in the original.

The adapter uses `learning related --l1-session <ID> --l1-lease <TOKEN>` with
the current worker lease, the first 1,000 Unicode characters of the admitted
message and its exact speaker scope. Exact identifiers and shared English terms
or Chinese bigrams help locate existing claims. With more than 512 heads, up to
32 indexed matches can enter the bounded scan. If there is no match, a verified
turn of at least eight characters can compare up to three permanent facts of at
most 512 bytes from the preceding 24 hours. The response marks these as
`recent_only`. A different identifier requires two other matching terms before
comparison. A room number may change for a group, while a different serial
number often identifies another device. Ordinary chat recall and unleased
lookups receive no extra recency context.

For an unambiguous single replacement, L1 can return the current fact ID, a
self-contained verbatim replacement, confidence and importance. Moon takes the
canonical key from that head and rechecks freshness and evidence before writing.
The prompt offers the short form only for eligible permanent facts. When
different kinds appear together, it lists the allowed IDs. Decisions and
preferences use the full format. The short form cannot change temporary or
disputed records or take part in a batch of changes. The transaction rechecks
the head and review status after inference. A model can still misjudge subject
identity. [Evaluation and limits](vault-judgement.md) ·
[Delayed corrections and Astra trial](vault-history.md)

A speaker can correct the subject of an earlier statement without repeating its
value. For example, an earlier turn names a notebook label and a later turn
changes which notebook it belongs to. L2 can cite both turns and propose the two
affected claims together. The model decides whether the reference is clear and
which details, conditions or uncertainties still apply. It can leave an
ambiguous target unresolved. Moon checks that the quotes exist, numeric literals
occur in the cited evidence and the target is current and within scope. An
assistant recalling a memory cannot independently confirm it.

Explicit corrections may supersede the supplied active head while keeping its
canonical key. Existing kind is preserved when reconciling legacy memories.
Confirmation and merge preserve exact existing content; automatic merge is
limited to identical content in the same scope and kind. The retained head keeps
citations, confirmation dates, expiry, aliases, and unresolved review
information. Different wording alone is not sufficient for an automatic merge.
Uncertain conflicts produce review items instead of rewriting a claim.

Temporary operational results receive `valid_until_ms` based on the newest
supporting evidence time plus `observation_ttl_hours`, not the date a historical
batch happens to run. New temporary claims use `observation`; legacy claims can
receive expiry while retaining their kind. `observed_at_ms` and
`last_confirmed_at_ms` distinguish source observation from later confirmation.
Expired memories leave normal recall. Within the same learning scope, fresh
evidence can still confirm or correct an expired head under its original key.
The learner checks its original citations before reconciling it. This does not
retroactively classify every old memory as temporary.

L2 gives first priority to memories that cite a selected original, even when the
memory paraphrases or translates the speaker's words. Other candidates are
chosen by recency and scored for a wording match. L2 considers up to 512
candidates and selects up to 128 matches. Each memory can bring up to eight
citations, with selected originals first. A memory with `citations_limited` has
additional citations beyond the packet. A prepared packet sets `context_limited`
when the candidate limit, the match limit or the character budget reduces
coverage. `omitted_memory_count` counts scored matches left out of the packet.
`candidate_scan_limited` means more candidates remained unscored. The model is
told when comparison is incomplete. If the oldest pending evidence is too large,
or no related claim and its original evidence can fit, preparation fails and
preserves the backlog. Inspect the packet before increasing its budget; do not
treat a partial packet as proof that no conflict exists. `learning status`
exposes review reasons and evidence session IDs for human inspection; it is not
an automatic review-resolution command.

## Daily schedule and recovery

The existing OpenClaw plugin service checks on startup and every 60 seconds. No
separate daemon or cron installation is needed. After the configured local time,
it works on evidence at or before that occurrence's fixed cutoff. If the gateway
starts late, it catches up the most recent due occurrence and can include older
unprocessed evidence. It does not replay a separate job for every missed
calendar day.

The date key uses the configured IANA zone. A skipped daylight-saving wall time
shifts forward by the gap; a repeated wall time shares one date key. Durable
keys such as `l2:2026-09-13:0` prevent a committed batch from running again
after a restart. Evidence newer than that day's cutoff waits for a later
occurrence.

With schema 14, each batch gives fresh evidence priority and respects the record
and packet budgets. The scheduler commits at most `max_batches_per_day` batches.
A database-wide lease prevents overlapping prepared runs. Expired leases become
failed attempts, and three failed attempts for a daily batch key exhaust that
key and stop work for that occurrence. Each attempt can call the configured
primary and, if enabled, one fallback. Failed input remains available for the
next due date; exhaustion does not delete or mark it processed.

The model gives related actions the same response-local `change_set`. All
unlabelled actions form one set, and a shared original citation connects sets.
If one action fails evidence validation, Moon defers its linked actions and
retains their evidence. A review in a set with factual edits holds those edits
for review. An independent valid set can still commit. A malformed proposal, an
untraceable citation or a conflicting target can fail the batch before any
change is saved.

SQLite validates the prepared snapshot and accepted actions again before
applying. A changed memory scope, stale target, expired lease, invalid citation,
or invalid accepted action rejects the transaction. Successful application
commits accepted memories, citations, indexes, embedding work, and the
non-deferred evidence ledger together. With schema 14, deferred sessions get one
routine retry on a later scheduled occurrence. Other batches continue on the
same day, including after a restart. If the retry still yields no accepted
action citing a previously deferred session, the session stays pending and
parks. An empty model response can finish fresh evidence without creating a
memory. It preserves a prior deferral.

Parked evidence becomes eligible for another review when Moon finds related new
evidence in the same scope, the L2 grounding rules change, or an operator
requests the specific session. Moon matches distinctive words from the new
evidence against the deferred turn and includes the matched turn in the review
packet. This lexical check can miss a paraphrase. A manual review can still
select the session. Each trigger permits one reconsideration under the usual
citation and grounding checks. If the evidence still lacks support, it stays
parked.

From Moon 2.6.2, gateway diagnostics distinguish fixed failure phases and codes,
for example `phase=normalise code=unsupported_number` or
`phase=model code=timeout`. L1 learning failures now report the same safe
phase/code pair as L2 synthesis. `phase=model code=backend_error` alone does not
identify authentication as the cause; correlate it with content-free host route
diagnostics. These fields never contain generated claims, original conversations
or arbitrary provider errors. A normalisation failure means the proposed JSON or
evidence did not pass Moon's checks; it does not imply that the model timed out.
An apply failure means the SQLite transaction was rejected, which can also
happen when L1 changed the memory scope while a longer L2 request was running.

The schema-13 adapter additionally distinguishes `runtime_unavailable`,
`runtime_setup_failed`, `authentication_failed`, `model_unavailable` and
`model_route_mismatch`. Known setup/auth/route failures do not try Moon's
fallback model. Locally detectable setup is checked before acquiring a source,
topic or daily-L2 lease. Source/topic jobs persist these codes as terminal
failures until explicit retry; daily session-L2 retains its existing bounded
daily-run policy.

Every helper response is checked against the selected provider/model. A
confirmed mismatch or unexpected host fallback prevents submission/application.
Successful daily-L2 `learning apply` metadata may include `execution`,
separating requested provider/model/reasoning from observed identity/backend.
Source and topic tools expose the same receipt as `model_execution`. Missing
observations remain `null`; they are not inferred from request settings.
`identity=verified` means both provider and model matched host metadata, not
independent server attestation. The current host does not expose reliable
transport reasoning effort; absence of fallback metadata is unknown, not a zero
count.

Use the [source-learning canary](source-learning-canary.md) for repeatable
isolated integration checks. It does not exercise the next scheduled session-L2
run or demonstrate general synthesis quality.

For an `unsupported_number` rejection, compare the number in the proposal with
the exact original quotes it cites. In an isolated copy, check the model's
proposed changes, the active revisions after application and the recalled packet
separately. When reviewing meaning, read the original messages in order and
check who spoke. A citation establishes where the text occurred.

Use the manual preparation/apply workflow below with a stable run key for a
deliberate retry. Ordinary daily retries remain limited to three attempts per
batch key.

## Inspect and rehearse with the CLI

The commands below continue using the temporary `learning_home` above and an
explicit database. They use synthetic text and make no model or gateway calls.

```bash
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" init
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  record --session-id learning-example --scope example <<'EOF'
User:
The Atlas project uses SQLite for its database.

Assistant:
Recorded the Atlas database decision.
EOF
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  --json learning status
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  --json learning related --scope example --query "Atlas database" \
  --limit 32 --max-chars 16000
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  --json learning prepare --run-key manual-example \
  --limit 32 --max-chars 64000 --preview
```

`status`, `deferred`, `related`, and `prepare --preview` require an existing
current-schema database and do not create, migrate, lease, or change it. Preview
returns the candidate packet with no `run_id`. `related` requires an explicit
scope and returns bounded claims with source citations. Treat this content as
private conversation data, unlike content-free runtime metrics.

To rehearse applying a reviewed proposal, prepare a real lease in the same
fixture and copy its returned `run_id`:

```bash
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  --json learning prepare --run-key manual-example \
  --limit 32 --max-chars 64000 --lease-ms 1200000 --max-attempts 3
```

Preparation is a write. `--before-ms` and `--after-ms` optionally bound evidence
completion times inclusively in Unix milliseconds. Lease length may be
1,000–86,400,000 ms, and manual `--max-attempts` may be 1–10. Keep a stable run
key when retrying; changing it bypasses that key's retry count.

Use `learning deferred --limit 32` to list session IDs and retry states. Page
forward using `--after-id`. The list omits conversation text.

To review one deferred session on request, supply
`--review-session <session-id>` and a new operation-specific `--run-key`. Add
`--preview` to inspect the selection without taking a lease. Preparing the
review does not approve a memory. The scheduler supplies `--occurrence` to group
its daily batches and `--rule-version` to identify the grounding policy. An
ordinary CLI review can omit the version to retain the existing policy identity.

For the fixture above, save this as `$learning_home/proposal.json`:

```json
{
  "actions": [
    {
      "action": "create",
      "canonical_key": "atlas:database",
      "kind": "decision",
      "title": "Atlas database",
      "content": "The Atlas project uses SQLite for its database.",
      "importance": 0.8,
      "confidence": 1.0,
      "evidence": [
        {
          "session_id": "learning-example",
          "quote": "The Atlas project uses SQLite for its database."
        }
      ]
    }
  ]
}
```

Replace `<prepared-run-id>` with the returned ID. First validate with rollback,
then apply only after reviewing the result:

```bash
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  --json learning apply --run-id '<prepared-run-id>' \
  --input "$learning_home/proposal.json" --dry-run
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  --json learning apply --run-id '<prepared-run-id>' \
  --input "$learning_home/proposal.json"
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  --json learning status
```

`apply --dry-run` requires a real active lease, validates and executes the
transaction, then rolls it back; it is not a substitute for read-only preview.
It leaves the lease available for a subsequent apply. Plain `apply` writes the
result and processes selected evidence. From 2.6.2, an optional top-level
`"deferred_evidence": ["selected-session-id"]` leaves those selected sources
pending; IDs must be unique and belong to that prepared selection. This field is
set by the adapter or reviewing operator, never accepted from model output. The
outcome reports `action_count`, `processed_evidence`, `selected_evidence`, the
deferred count as `deferred_evidence`, and `deferred_session_ids`. Committed
`prepare` replies and `status` run records include the deferred count.
Reapplying a committed run returns its stored result. `--input -` accepts the
same JSON through stdin. These commands do not ask a model to generate
proposals.

To abandon an uncommitted prepared run, use the same temporary home:

```bash
moon --home "$learning_home" --database "$learning_home/state/moon.sqlite" \
  --json learning fail --run-id '<prepared-run-id>'
```

`fail` releases its lease without processing evidence. A dry run does not make
the snapshot immune to later changes; fail and prepare again if validation
reports that the scope changed. Manual `apply` accepts at most 32 actions and
enforces storage invariants. Review the meaning of manually authored proposals
against their original evidence before applying them.

## Reviewed learning from captured sources

This section describes the manual workflow. For the background worker and its
separate scope permissions see
[automatic learning and graph maintenance](#automatic-learning-and-graph-maintenance).

Completed-session evidence and external sources carry different authority. An
article is not a user instruction, and a captured author's statement is not a
verified fact merely because a model extracted it. Source learning therefore
uses its own durable job and approval contract; it does not submit external text
to the conservative session-L2 action validator.

An import with explicit `--allow-learning` creates its source revision and
required pending work in the same transaction. `source learning prepare` leases
one bounded packet for an authorised caller; `--preview` inspects it read-only.
The caller may use its configured host model to propose useful verbatim quotes.
The optional OpenClaw `moon_source_learn` tool provides this explicit step using
the enabled L1 route, reasoning, fallback and timeout. It requires trusted owner
authority and an explicit configured Moon home, caps the body at 64 KiB, and
submits review proposals only. Moon's CLI performs no inference and stores no
provider credentials.

`source learning submit` accepts version-1 JSON with a `claims` array. Each
entry contains an exact `quote`, optional `start_byte`, and optional
`valid_until_ms`. Unknown fields, unsupported versions, altered quotations and
invalid ranges are rejected. The submission is tied to the prepared job and
lease; revision, eligibility and lifecycle changes invalidate late results. It
remains a proposal until a reviewer inspects `source learning status
--job-id`
and approves the exact result hash using `accept --yes`. Model output cannot
supply this caller-side approval.

Accepted source claims retain attribution and exact source support. Recall
checks current support and expiry; source withdrawal stops learning and normal
recall immediately. Restoring a source can reactivate previously accepted
current/eligible quotes, but does not approve new claims. Rejected proposals,
failed attempts and expired leases remain inspectable and recoverable under
bounded retry rules. Failure reporting takes a fixed code rather than a provider
error body.

Use `source claims list/get` to inspect claims, `source state` for lifecycle
state, and `source delete-preview` before any explicitly authorised
`delete-apply --yes`. A changed deletion plan is rejected. Deletion affects the
working database; it cannot erase backup copies or retract text previously
provided to a model.

The
[source-storage workflow](source-storage.md#extract-and-review-source-claims)
contains examples in a temporary home. Source extraction only proposes verbatim
claims. Existing L1/L2 model configuration continues to govern completed-session
learning; the explicit source tool reuses L1 routing with its own fixed
verbatim-extraction prompt.

The subsequent schema-11 [topic workflow](topics.md) adds revision-bound
cross-source compilation and transitive freshness checks. It has separate jobs
and typed statements; optional `moon_topic_compile` reuses enabled L2 routing
with a fixed prompt and submits review only. The completed-session L2 scheduler
does not compile topics.

## Before deploying to an existing runtime

Moon 2.10.0 accepts schemas 6 through 28 and migrates to schema 28.
[The migration guide](migration.md) covers recoverable intake, graph review and
daily model reservations. Keep the pre-upgrade schema-21 backup for rollback to
2.9.5. Schema 21 links a human citation to a verified delivered proposal when
both exist. L1/L2 introduced schema 8; source storage, reviewed learning and
topics add schemas 9–11, retrieval-validity optimisation adds schema 12, and job
diagnostics adds schema 13. Moon 2.8.0 adds the session retry ledger in schema
14, audience-bound learning in schema 15, and verified per-turn sender records
in schema 16. Schemas 17–19 preserve original ownership, record reply-time room
access and separate private learning by verified speaker. Schema 20 adds bot
provenance and tracks linked Discord memory owners. Existing global evidence
stays in the operator review collection. Back up with the currently installed
pre-upgrade executable, export memories, and preserve the existing OpenClaw
configuration and any `moon.toml` before an authorised deployment. The export is
a generated view, not a replacement for the complete SQLite backup. Keep the
previous binary and its matching database backup: an older binary must not open
the newer schema.

Validate a copy with the new binary, inspect the L2 preview and proposed
actions, and verify the selected model route before enabling L2 in the live
file. `config validate` alone does not perform these checks. Use the signed
updater's rollback workflow for installation; do not replace a running binary or
plugin by copying development build files over it. See
[updating.md](updating.md), [openclaw-canary.md](openclaw-canary.md), and the
[recall evaluation protocol](memory-improvement-plan.md) for deployment and
quality gates.
