# Moon OpenClaw adapter

The 2.10.0 adapter pairs with the schema-28 Moon binary and requires OpenClaw
2026.12.7 or later. Select the built-in engine for the on-demand vault.

The adapter offers `moon_search`, `moon_read`, `moon_links` and `moon_browse` as
ordinary OpenClaw tools. They use the matching Moon binary for read-only access
to explicit public facts and skills. Configure `moonPath` and `moonHome` on the
plugin. The optional `moon_write` tool accepts an explicit save or correction in
a personally authenticated chat. Allow the optional `moon_private_search` and
`moon_private_read` tools for private recall on an isolated personal Control UI
Gateway. Use an owner-created draft chat with no public link or outward
delivery. The Gateway must bind its single trusted-proxy email to the only
active personal profile. Each exact read returns the current record and its
original evidence citation. The owner can subsequently choose to share
conversation history containing delivered text.
[Private recall](../../docs/vault-writes.md)

Under the built-in engine, setting `learningEnabled: true` explicitly also
starts a worker to drain admitted L1 jobs, judge links and run enabled nightly
or weekly review. While discovery is running, Moon periodically rechecks the
citations of existing links. A verified L1 turn may compare recent facts in the
same speaker scope when the wording changes.
[Model evaluation](../../docs/vault-judgement.md). A weekly review has its own
opt-in schedule and model-call budget.
[Weekly workflow](../../docs/vault-weekly.md) ·
[Relationship workflow](../../docs/vault-links.md). Ordinary replies perform no
automatic Moon recall. [Public vault](../../docs/public-vault.md) ·
[Writes and recovery](../../docs/vault-writes.md)

The adapter also registers the `moon` context engine. When the profile selects
that engine, the OpenClaw main model decides whether to recall saved facts,
request original messages, flag an ambiguous reference or skip recall. Moon
supplies the selected evidence within the current audience and packet budget,
then records eligible completed turns for learning. Set `automaticRecall: false`
on this engine to keep verified intake while skipping pre-reply recall. Audience
and delivery checks still apply. With recall enabled, direct answers and
requested history take priority over single-hop connections. A link between
direct hits preserves each hit's own history permissions.

With the memory slot set to `none`, Moon verifies an active personal WebChat
input against the exact run, non-incognito session, sender and human creator.
This permits private learning from an accepted user entry. WebChat replies still
have public-only recall.
[Bilingual field pilot](../../docs/vault-field-pilot.md#bilingual-graph-pilot)

For automatic maintenance in an isolated profile, initialise a fresh home with
`config init --automatic`, review the configured model routes and set
`learningEnabled: true`. Explicit `learning.auto_process_scopes` in `moon.toml`
also allow the worker to prepare and submit eligible queued source and topic
jobs for independent nightly review. The automatic preset also holds all L1 link
proposals for that nightly check with `learning.l1.require_link_review`.
[Automatic setup](../../docs/learning.md#automatic-learning-and-graph-maintenance)

Use the matching 2.10.0 binary, adapter and skill. See
[audience rules and legacy review](../../docs/memory-privacy.md). For a first
installation, use [getting started](../../docs/getting-started.md). For an
existing installation, use [updating](../../docs/updating.md); do not copy this
file over a running plugin or link a mutable development checkout into
production.

## Installation and upgrade checks

The signed updater treats the binary, adapter, skill and database as one
compatibility set. Moon 2.10.0 retains the six-file bundle for older updaters.
Its companion documentation must be installed from the same reviewed release tag
when an agent needs local references. Refresh separately installed skill copies
as well. The upgrade guide explains which skill files are updated automatically
and how to preserve local edits.

For the on-demand vault, confirm the original engine and memory provider are
still active. Check the loaded tool list and open an exact public revision.
[Verification](../../docs/getting-started.md#verify-the-installation)

For automatic recall with the Moon context engine, check the following.

1. The configured `moonPath` resolves to the intended binary and `moonHome`
   identifies the intended runtime. Inspect `moon --json --version` and health.
2. Moon owns the context-engine slot, `automaticRecall` is enabled and the
   plugin has the required recall hook permissions. A loaded plugin alone does
   not prove native recall.
3. A new real chat turn receives the expected recalled context. Use the
   [isolated canary](../../docs/openclaw-canary.md) before live changes.
4. L1 and, if enabled, L2 can use their configured routes. A healthy database
   does not prove model authentication or account access.

The recommended context cap is `maxChars: 8000`; the compiled fallback remains
3,500 for compatibility. The cap is a ceiling, so small results do not get
padded. Source/topic preparation has a separate input budget. See
[packet selection](../../docs/packet-selection.md) for the measured trade-off.

## Recall and ownership

With an explicit `plugins.entries.moon.hooks.allowConversationAccess=true` grant
and prompt injection allowed, recall uses `before_prompt_build` for both native
and stock runtimes. The hook returns a defensive `prependContext` packet;
`assemble` then passes messages through to prevent duplicate injection. This
fixes OpenClaw 2026.9.7 native-owned routes, which omit context-engine assembly.
Stock assembly on hosts without the hook or its permission is limited to
explicitly published records and needs a host-resolved model route. Native
routes that skip assembly require the authorised prompt hook. See
[native recall compatibility](../../docs/openclaw-canary.md#native-recall-compatibility)
for the concrete deployment settings and synthetic acceptance check.

The main model plans from the current request and up to two already-visible,
verified excerpts from the same conversation. Planning uses one detached,
tool-free call. A second call selects supporting IDs when Moon finds eligible
candidates. An opt-out causes zero stored-memory reads. The original-message
source defaults to the current conversation. Retrieving other conversations
requires an explicit request and the appropriate reader grant.

The adapter enforces the following boundaries.

- SQLite retrieves eligible public and private records for up to three searches
  under one audience, count and character budget. Moon rechecks private access
  before sending candidates to the model and before contributing selected
  evidence to the answer.
- The selected agent harness continues to own automatic transcript compaction.
  Moon delegates explicit compaction only for an identified stock OpenClaw
  harness and safely refuses the lossy generic fallback for Codex or an unknown
  harness.
- Moon also registers the optional `moon-local` compaction provider. When
  selected through `agents.defaults.compaction.provider`, it replaces only the
  safeguard summarization call. OpenClaw still chooses safe transcript and tool
  boundaries, preserves recent turns, writes checkpoints, and owns rollback.
- Retrieval failures fail open by default and preserve the original messages.
- The durable `commitTurn` hook stores the accepted human message for its
  recorded owners with a verified speaker identity. Confirmed Discord replies
  can be recalled as role-labelled history by their verified delivery owners.
  When a human accepts a standing proposal, L2 can use the preceding verified
  delivered reply alongside the complete human response. Both citations keep
  their respective authors. Tool traffic stays outside learning evidence.
  OpenClaw supplies the closed transcript range; Moon never rereads the growing
  transcript. Its advancement identity and evidence commit in one SQLite
  transaction, so retries cannot duplicate evidence or learning.
- With a
  [personal profile](../../docs/memory-privacy.md#personal-openclaw-profile),
  authenticated Discord, Control UI, TUI and enrolled direct chat messages can
  share the same private owner. Private recall uses verified Discord delivery.
  Fresh posts by other bots in configured Discord text rooms can enter the
  profile owner's L2 queue with bot authorship.
- Storage failures reject the commit for OpenClaw's durable retry queue, even
  with `failOpen` enabled. Model-based extraction is best effort after the
  commit; a crash after the evidence write can skip extraction, but preserves
  evidence for optional L2 synthesis. Heartbeats, plugin-level disabled
  learning, and turns without a visible answer are no-ops. Disabling only L1
  still records evidence.
- L1's configured primary or fallback model may propose up to
  `learningMaxMemories` memories, three by default. Exact-quote, numeric,
  confidence, importance, target and freshness checks run before a proposal
  reaches SQLite.
- L2 is disabled by default. When enabled, the plugin service reconciles bounded
  evidence batches daily, using durable leases, date keys, and three attempts
  per batch key. It retains review items for uncertain conflicts, preserves
  evidence, and never merges differently worded claims automatically. The model
  can cite multiple original turns to interpret a correction. Linked changes
  succeed together. An independent change can still commit when a separate group
  is deferred. With schema 14, the scheduler continues through fresh batches and
  gives rejected evidence one routine retry on a later occurrence. Further
  attempts require related new evidence, changed grounding rules, or an explicit
  session review. Fixed failure phases and codes never include generated claims
  or provider error bodies.
- When optional recall finds no supporting record, the replying model can use
  the skills authorised for the request. A request limited to saved memory or
  asking for original messages can receive a notice about that source. If a
  reference is ambiguous, the replying model decides whether to clarify.
- The optional `moon_source_learn` tool explicitly processes one queued eligible
  source and submits verbatim proposals for separate review. It does not approve
  claims or run from the scheduler.
- Non-trivial context requests update a local, content-free metric row with
  injection state. Logs expose only its opaque request ID and numeric summary
  for optional human review.
- Completed-turn learning and native compaction emit content-free operational
  events; Moon's embedding worker records its own batch counts.

Moon ranks lexical and hybrid search results locally. OpenClaw sends the
permitted candidates to the selected chat model for the evidence decision.
Hybrid mode uses Moon's local multilingual embedding model through one private
stdio child owned by the adapter. The child has no network port and is stopped
when the adapter is disposed. Raw evidence is not embedded; active memories are
queued ahead of reference documents. Hash vectors exist only for offline
plumbing tests.

All model work stays inside OpenClaw's provider runtime. The runtime's
`moon.toml` supplies independent L1 and L2 models, reasoning, fallbacks,
timeouts, requested output limits, and optional prompt files. Unset fields
inherit the existing plugin/OpenClaw settings. With no file, L1 keeps its
existing route and L2 is disabled. The Astra starter uses `low` for L1 and
`xhigh` for L2. Custom prompts supplement fixed evidence guards and must be
readable UTF-8 files no larger than 64 KiB. Config is reloaded per completed
turn and scheduler tick; in-flight work keeps its initial settings.

For interactive extraction, the owner must allow the optional
`moon_source_learn` tool in the host tool policy and configure an explicit
`moonHome`. Invoke it with
`{"scope":"project:canary","source_key":"canary-learning"}`; the key is optional
and scope is mandatory. The tool is available only to trusted owner contexts
with V2 current-invocation authority. It reloads L1's enabled state, model,
reasoning, fallback and timeout for each invocation; its fixed source prompt
does not reuse the optional session-L1 prompt file. It reads at most 64 KiB of
body plus bounded provenance, disables model tools, and accepts only strict
bounded JSON with exact verbatim quotes. It returns a review job ID and result
hash without the captured text or lease token. Failures use fixed codes and
release the current attempt when possible. The operator can inspect
`source learning status` and accept the exact hash. When the plugin explicitly
enables learning and L2 is enabled, the tool enrols its new proposal for
independent nightly model review. See the
[source workflow](../../docs/source-storage.md).

The optional `moon_topic_compile` tool uses the same owner authority, explicit
home, current-invocation, cancellation and review boundaries for topic jobs.
Invoke it with `{"scope":"project:canary","topic_key":"canary-storage"}` after
allowing it in host tool policy. It uses enabled L2 settings and a fixed typed
statement prompt, with a 64 KiB full-snapshot bound. Factual blocks must match
an accepted source claim or parent fact exactly; generated statements cannot be
promoted to facts. Interpretation/disagreement/question blocks stay labelled.
The tool submits a review result and never calls `topic accept`. See
[reviewed topics](../../docs/topics.md). Both optional tools are declared in the
plugin manifest. Scheduled work has its own scope list.

The automatic preset also sets four
[daily call limits](../../docs/learning.md#daily-model-reservations). Each
automatic worker lease and each additional fallback spends one reservation from
its class. Check `learning status` for remaining capacity. Keep the plugin and
binary versions matched. Manual tools and foreground calls remain outside these
limits.

On the verified native Codex setup, the `openai` provider uses OpenClaw's Codex
plugin, the app's Codex binary, and `homeScope: "user"` with the existing user
`CODEX_HOME` OAuth. Moon owns no provider credentials, creates no second login,
and prints no arbitrary provider failure bodies. Turn transcripts and proposals
sent to the Moon binary use stdin and are not exposed in process arguments.

Moon model calls use the neutral `runEmbeddedAgent` runtime API. Every learning
or summarization attempt gets a fresh
`agent:<owner>:internal-session-effects:incognito-<id>` session key with
`sessionPersistence="detached"`, including fallback attempts. This preserves
agent ownership, selects an ephemeral native Codex thread, and keeps OpenClaw's
session in memory. Ambiguous ownership is rejected. Helpers do not reuse the
completed turn's transcript, and their tool route is disabled. File-backed
session targets are not accepted by this runtime. Cancellation stops routing
without starting a fallback, and only final answer payloads are accepted.

The native Codex backend inspected with OpenClaw 2026.9.4 ignores
`max_output_tokens`; Moon cannot enforce that limit on native routes. Supported
stock routes receive an advisory provider request. Input size, timeout, actions,
daily batches, and attempts have separate limits. A successful model-route probe
does not establish synthesis quality or an exact subscription-usage budget.

OpenClaw 2026.9.7 treats a non-empty `streamParams` object as a transport
override that excludes native Codex. Moon consults the supported runtime-policy
helper and omits the advisory output-token hint for native runtimes and
implicitly routed OpenAI models. Explicit stock runtimes and ordinary local
providers retain the hint. Moon leaves route and authentication selection to
OpenClaw instead of forcing a runtime or changing credentials. L1 and L2
failures report fixed phase/code diagnostics without provider error bodies.

Moon 2.7.0 verifies the returned provider/model for each model helper, rejecting
confirmed route mismatches or unexpected host fallback before submission.
Source/topic results include `model_execution`; daily-L2 apply records the same
optional `metadata.execution`. Requested reasoning is kept separate from
observed execution, with missing values represented as `null`. In particular,
missing fallback metadata does not mean zero fallback attempts. Known
setup/auth/route failures stop Moon fallback; source/topic jobs retain a
terminal fixed diagnostic until explicit retry. The binary and adapter must be
deployed together for schema-13 diagnostic codes. See
[the reusable canary](../../docs/source-learning-canary.md).

Moon retains its existing configured model routing through this API. Switching
to OpenClaw's session-bound `llm.complete` API requires a separate operator
decision because explicit model selection needs an `llm.allowModelOverride`
grant. This release does not change those permissions.

The compaction provider uses `compactionModel` (default: `primaryModel`) with
`compactionReasoning=off` by default, disables the underlying model fallback
chain, and runs in an isolated raw-model session without Moon retrieval or
tools. The configured OpenClaw provider must support its native thinking-off
request shape. Host identifier-preservation settings are included in the summary
prompt. OpenClaw falls back to its configured built-in compaction model if the
provider fails or returns no summary. For a local-only privacy boundary, point
both settings at the same local provider/model and keep OpenClaw's explicit
compaction model local as well.

OpenClaw keeps native automatic transcript compaction because the adapter
advertises `ownsCompaction=false`. Moon owns retrieval and bounded packet
assembly, not transcript replacement. Selecting `moon-local` changes the summary
generator, not that ownership boundary.

The summary input contains semantic messages rather than raw provider objects:
stored thinking and message bookkeeping are excluded, visible text and complete
tool exchanges remain, and recognised media bodies receive omission markers.
This only changes the model input, not the stored source transcript.

The opt-in [proactive compaction profile](../../docs/compaction.md) uses the
host's supported preflight check at 240,000 active transcript bytes, with a
20,000-token recent-tail setting and three recent turns of safeguard context.
Older eligible history is summarised before the next request. Both host and
model compaction deadlines are five minutes to allow existing backlogs more
time. The byte limit is a starting point for local-model testing, not an exact
token count or a completion guarantee. Native Codex harnesses keep their own
compaction policy. Moon installs no wall-clock compaction timer.

Use the repository's [`SKILL.md`](../../SKILL.md) for agent operations and
[`docs/learning.md`](../../docs/learning.md) for configuration, daily
scheduling, freshness, review limits, migrations, and isolated CLI rehearsals.
See [`docs/memory-improvement-plan.md`](../../docs/memory-improvement-plan.md)
for the metrics commands, privacy boundary, and multi-day recall evaluation
before changing retrieval policy.
