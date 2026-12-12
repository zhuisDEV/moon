# Changelog

## 2.10.0 - 2026-12-12

- [Automatic learning](https://github.com/zhuisDEV/moon/blob/v2.10.0/docs/learning.md#automatic-learning-and-graph-maintenance)
  can process verified turns and approved source and topic queues, judge links
  and organise categories. The Moon engine can capture turns with pre-reply
  recall disabled. With the memory slot off, personal WebChat intake verifies
  the active event and human session creator. Reply context stays public-only.
  New automatic configurations require independent nightly approval of L1 links.
  Existing configurations keep their previous policy.
- Schema 28 reserves daily model attempts across worker restarts. The automatic
  preset protects conversation intake from graph, knowledge and review traffic.
  Fallback calls spend separate reservations. Capped discovery favours
  distinctive subjects and reduces speculative comparisons.
  [Continuous workload results](https://github.com/zhuisDEV/moon/blob/v2.10.0/docs/vault-capacity.md)
- Schema 27 checks stored links in bounded passes and nominates repairs when
  evidence changes. L1 now distinguishes exact identifiers, recognises shared
  Chinese phrases and can compare recent facts across languages. See the
  [bilingual benchmark](https://github.com/zhuisDEV/moon/blob/v2.10.0/docs/vault-judgement.md)
  for model-specific results.
- Discovery reduces repeated template work and gives stronger matches precedence
  when records have different identifiers. A correction during review can
  nominate the new version. Damaged proposals no longer block healthy reviews.
  L1 offers the short replacement format only for eligible facts.
  [History replay and Astra trial](https://github.com/zhuisDEV/moon/blob/v2.10.0/docs/vault-history.md)
- Schema 26 prioritises changed records, distinctive terms and reviewed
  neighbours for graph discovery. Public search includes current links and
  optional automatic recall can follow one hop within the original budget.
  Public reads and fuzzy search use more selective SQLite lookups. Bounded
  search recognises unsegmented Chinese phrases. Reviewed links can survive when
  both records match directly.
- Authenticated owners in unshared Control UI drafts on a dedicated personal
  Gateway can search current private memories and cite the original behind a
  correction. Private lookup can follow one independently reviewed link after a
  literal match. Reconciled claims cite the latest supporting utterance. Public
  and private lookup recognise subjects in Chinese questions such as
  “金丰的付款条件是什么？”. See the
  [three-session trial](https://github.com/zhuisDEV/moon/blob/v2.10.0/docs/vault-judgement.md#three-session-supplier-trial).
- Agents can search and open publications, make authenticated saves and
  corrections, follow reviewed links and browse reviewed categories with
  OpenClaw's built-in context engine. Nightly and weekly review have separate
  schedules. The Moon context engine remains selectable.
- The local operator can export a single scope to an owner-only archive and
  verify it offline. Schema 25 retains the association between new weekly
  approvals and the revisions they changed.
  [Audit guide](https://github.com/zhuisDEV/moon/blob/v2.10.0/docs/vault-audit.md)
- Signed updater checks support the built-in context engine and preserve its
  selected memory provider across upgrade and rollback.
- Graph discovery keeps identifiers such as `RM-728` intact beside Chinese text
  and distinguishes hyphens from underscores. Existing postings refresh when the
  worker revisits each record.
- Moon requires serde_json 1.0.157 or later for its JSON parsing fixes.

Moon 2.10.0 requires **OpenClaw 2026.12.7 or later**. Signed archives support
macOS 13+ and GNU/Linux with glibc 2.35+ on arm64 and x86_64. The signed update
accepts schemas **6–28** and migrates to **schema 28**. Use the installed binary
to back up before upgrading. Keep the matching schema-21 backup and binary for
rollback to 2.9.5. If your signed 2.9.5 installation uses OpenClaw’s built-in
context engine, follow the
[one-time vault bridge](https://github.com/zhuisDEV/moon/blob/v2.10.0/docs/updating.md#first-vault-release-from-an-installed-295-profile)
to preserve your engine and memory selections.

The six-file compatibility bundle includes the binary, adapter and managed
OpenClaw skill. **Refresh separately installed copies of `SKILL.md`** and
install any local guides from the same `v2.10.0` tag.

## 2.9.5 - 2026-12-07

- Pass each selected model's supported reasoning efforts to native Codex.
  Detached L2 calls now honour `max` on both the primary and fallback models
  when supported. L1 continues to honour its own reasoning settings.
- Show the requested reasoning for each learning route in the operator probe and
  report when native Codex leaves the output-token limit unenforced.
- Update the release-signature dependency `curve25519-dalek` to 5.1.0 for
  RUSTSEC-2026-0620.

Moon 2.9.5 uses schema **21** and accepts signed updates from schemas **6–21**.
The six-file compatibility bundle refreshes the managed OpenClaw skill.
**Refresh separately installed copies of `SKILL.md`** and use the guides from
this tag.

## 2.9.4 - 2026-11-23

- Let the replying agent use an authorised skill when an optional Moon lookup
  finds no supporting record. Explicit requests for saved memory or original
  messages can still receive a notice about that source.
- Cover the FO packing list question with both an empty lookup and a rejected
  candidate. Both paths preserve the question and available skill context.
  Existing audience checks and original-message restrictions continue to apply.
- Update the locked Rust `url` dependency to 2.5.9 for RUSTSEC-2026-0592.

Moon 2.9.4 uses schema **21** and accepts signed updates from schemas **6–21**.
The six-file compatibility bundle refreshes the managed OpenClaw skill.
**Refresh separately installed copies of `SKILL.md`** and use the guides from
this tag.

## 2.9.3 - 2026-11-22

- Give a slow OpenClaw Gateway one more native readiness check within the
  two-minute startup limit. Moon verifies that the same service process passes
  the check. A startup failure still rolls back the update.
- Cover both recognised slow-start responses, a genuine startup failure, and a
  failed recheck in regression tests.

Moon 2.9.3 uses database schema **21** and accepts upgrades from schemas
**6–21**. Back up with the installed binary before updating. The installed
updater controls Gateway startup during the upgrade. The signed six-file bundle
refreshes the managed OpenClaw skill. **Refresh separately installed copies of
`SKILL.md`** and use the guides from this tag.

## 2.9.2 - 2026-11-22

- Document the verified reader list required by `moon privacy history` and how
  it works with the conversation key.
- Clarify that the verified Discord DM grant covers saved facts and withholds
  original messages and assistant replies.
- Explain which diagnostics can migrate an older database and how to use the
  installed binary for pre-upgrade health checks and backups.

Moon 2.9.2 uses database schema **21** and accepts schemas **6–21**. Back up
with the installed binary before upgrading. The signed release uses the six-file
compatibility bundle, and the updater refreshes the managed OpenClaw skill.
**Refresh separately installed copies of `SKILL.md`** and use the guides from
this tag.

## 2.9.1 - 2026-11-21

- Fix private DM recall when a question ends with reply-format instructions. The
  OpenClaw main model selected for the turn identifies the requested fact. An
  opt-out skips stored-memory reads.
  [Issue #18](https://github.com/zhuisDEV/moon/issues/18)
- The main model can resolve follow-ups, ask for clarification and split a
  question into up to three searches. Moon checks the audience and available
  sources for every search. The model selects supporting IDs and Moon supplies
  the original record wording to the answer. Earlier revisions and dated
  originals are available when the question and the reader grant permit them.
- Scope preference learning to the circumstances the speaker described. L2 can
  flag an existing preference for review when its original evidence supports
  only a narrower request. L2 can link a short acceptance to a specific,
  verified delivered proposal. Moon checks both sources and records them
  together. An ambiguous response can stay unresolved.

Moon 2.9.1 accepts database schemas **6–21** and migrates to **21**. Back up
with the installed pre-upgrade binary and keep the schema-20 backup for rollback
to 2.9.0. The signed release uses the six-file compatibility bundle. **Refresh
separately installed copies of `SKILL.md`** and use the guides from this tag.

## 2.9.0 - 2026-11-20

- L1 can recognise a short correction without a cue word. When the current turn
  cannot support the whole change, its original evidence stays available to L2.
  L1 may run more often on short messages.
- L2 can use several original messages to interpret a correction. It can carry
  an unchanged detail forward when the user changes its owner or referent, and
  leave ambiguous corrections unresolved.
- Moon verifies exact citations, numeric literals, privacy scope and active
  targets. It saves linked proposals together, including their citations and
  revision history.

Moon 2.9.0 uses schema 20 and the six-file signed bundle. Refresh separately
installed copies of `SKILL.md` and use the guides from this tag.

## 2.8.2 - 2026-11-20

- Restore private recall in one-to-one Discord DMs when OpenClaw’s native memory
  is disabled. Moon verifies the original post, its author and the sole
  recipient in an isolated per-account, per-peer session. Shared rooms on this
  path continue to receive public recall only.
- When reply instructions obscure an otherwise unanswered DM search, retry the
  leading question under the same verified permissions.

Moon 2.8.2 keeps database schema 20 and the six-file signed bundle. Refresh
separately installed copies of `SKILL.md` and use the guides from this tag.

## 2.8.1 - 2026-11-19

Moon 2.8.1 accepts database schemas **6–20** and migrates to **20**. Back up
with the installed binary before upgrading. Keep the schema-19 backup and
matching runtime if you may need to roll back to Moon 2.8.0.

The signed update keeps the six-file layout for older updaters. Refresh every
separately installed `SKILL.md` copy and use the guides from the same tag.

- Link a personal OpenClaw profile to a private Moon collection across Discord,
  TUI, the Control UI and supported direct chats. Operators can opt into
  enrolling the first verified human sender on a new channel account.
- Preserve the link requirement for cross-channel Discord collections after the
  Master setting is disabled or changed.
- Keep human learning active in Discord rooms with another bot. Schema 20 also
  records a bot's new posts as bot-authored evidence for the linked person with
  access to the room and its history. Replies there use public Moon context.
  [Setup and privacy rules](docs/memory-privacy.md#personal-openclaw-profile)
- Restore verified human learning in ordinary Discord text rooms when OpenClaw's
  native memory is disabled. Moon matches the accepted text to a single original
  post and binds ownership to its verified author. Replies on this path use
  public Moon context.
- Let L2 correct expired observations and report when candidate limits make its
  input incomplete. Protect recorded evidence against replacement through raw
  ingestion in operator scopes.
- Check the full candidate database before automatic rollback, resolve the
  installed skill in the selected OpenClaw profile, and verify the source of
  adapter and skill files when building release archives.

## 2.8.0 - 2026-11-19

Moon 2.8.0 accepts database schemas **6–19** and migrates to **19**. Back up
with the installed binary before upgrading. The public collection starts empty.
Existing global memories remain available for operator review. Assign them to
one private owner only if you can attest to the ownership of the entire
collection. Moon filters what enters chat context. Host file access, shell
commands and session-history tools retain their own permissions.

The signed bundle keeps the six-file layout for older updaters. Refresh every
separately installed `SKILL.md` copy and use the guides from the same tag.

- Preserve the verified source speaker when recalling private conversation
  memories. Schema 19 separates learning by speaker within each owner set.

- Use room access to record private owners separately for incoming questions and
  delivered replies. Search private memories that every destination reader owns;
  preserve existing records when migrating to schema 18.

- Separate a conversation's owners from its potential readers, retain confirmed
  private replies as role-labelled history, and support one-time private
  ownership of the pre-cutover global memory collection.

- Record the verified author of each new private chat turn and add a local
  `privacy by-sender` lookup. Schema 16 preserves unknown historical authors.

- Add audience-checked private conversation memory, explicit public sharing and
  withdrawal. Schema 15 quarantines legacy globals for local review.

- Give rejected session evidence one routine L2 retry. Schema 14 retains
  unresolved evidence for related new information, changes to the grounding
  rules, or an explicit session review. Fresh evidence continues through the
  daily batch budget.

## 2.7.0 - 2026-11-17

- Refresh vulnerable locked dependencies before publication: bundled SQLite is
  now 3.54.1 through rusqlite 0.41.1, with patched TLS, certificate roots, QUIC
  and I/O dependencies. The database schema remains 13.
- Avoid repeated SQLite 3.54 metadata-query recompilation while preserving
  read-time validity checks. The patched-engine 8,000-character benchmark meets
  50 ms warm lexical p95 at 1k and 10k references with exact packet parity.

- Add SQLite source capture with immutable revisions, provenance, exact
  citations, reviewed verbatim claims, withdrawal/restoration and explicit
  deletion plans.
- Add recoverable source-learning and topic-compilation jobs. Optional OpenClaw
  tools use independent L1/L2 routes and leave proposals pending separate
  review. Typed topics retain revision-bound evidence and exclude stale support.
- Apply numbered migrations 9–13 transactionally. Use FULL SQLite durability,
  bounded fixed job diagnostics and explicit retry for setup/authentication
  failures.
- Improve evidence selection while keeping qualifications and independent
  premises. Optimise validity lookup without relaxing freshness or scope checks.
  Document 1,000/10,000-reference measurements and the 8,000-character
  recommendation; the compiled packet default remains 3,500.
- Verify returned model identity while distinguishing requested effort from
  unknown execution metadata. Add a resumable isolated real-model canary with
  review gates.
- Harden updater preservation of learning jobs and complete skill directories;
  refuse automatic restoration over newer learning or conflicting skill edits.
- Rewrite first-install and upgrade guides and update `SKILL.md`. **Refresh all
  separately installed skill copies.** This first release retains six signed
  payloads for compatibility with 2.6.6; copy supporting guides from tag
  `v2.7.0`. Future releases can use the new documentation-aware bundle reader.

## 2.6.6 - 2026-10-03

- Allow up to two minutes for OpenClaw gateway startup and the full plugin
  doctor during signed updates and rollback. OpenClaw 2026.9.7 can legitimately
  exceed the previous 30-second cap; readiness and plugin validation still run
  and failures still trigger rollback.
- Add a regression test exercising successful startup and a failed plugin check
  after the previous deadline. TLS trust support from 2.6.5 is retained.

## 2.6.5 - 2026-10-03

- Honour the host-provided `SSL_CERT_FILE` CA bundle for release metadata,
  signatures, redirects, and archives, fixing `UnknownIssuer` behind OpenClaw's
  HTTPS egress proxy while retaining bundled Mozilla roots and TLS validation.
- Reject unreadable, empty, oversized, and malformed CA bundles before release
  downloads without exposing bundle contents or private paths in diagnostics.
- Add isolated TLS regression tests for CA acceptance, unknown issuers,
  certificate expiry, hostname verification, and bundle validation. Signed
  release verification, rollback protection, and database schema are unchanged.

## 2.6.4 - 2026-10-03

- Restore automatic recall on OpenClaw 2026.9.7 native routes through an
  explicitly permitted prompt-build hook, with legacy assembly fallback,
  admission-aware retrieval reuse, helper/heartbeat exclusion, and bounded
  content-free delivery metrics.
- Prevent advisory output-token hints from making native learning routes
  ineligible. Preserve explicit stock-runtime hints, configured models and
  reasoning, and detached helper sessions. Report safe L1 failure phases and
  codes alongside L2 diagnostics.
- Cover native recall and helper-route compatibility in the offline adapter
  suite and document the separate live deployment permission and canary checks.

## 2.6.3 - 2026-09-17

- Update the locked Rustls dependency to 0.23.45 for RUSTSEC-2026-0285.
- Remove stored reasoning and provider bookkeeping from Moon's compaction prompt
  while preserving conversation text, complete tool exchanges and previous
  summaries. Mark recognised media omissions explicitly.
- Add an opt-in stock-OpenClaw proactive compaction profile using the native
  active-transcript byte threshold, oldest-prefix selection and recent-tail
  retention. Document the durable-turn maintenance limitation and separate
  host/model deadlines, both set to five minutes by the opt-in profile so
  existing backlogs have more time; no live configuration is changed by a Moon
  update.

## 2.6.2 - 2026-09-14

- Report fixed L2 failure phases and codes without logging provider bodies,
  generated claims, conversation text or arbitrary exception messages.
- Make the L2 prompt state the validator's numeric and field bounds, require
  narrow claims grounded in the newest citation, and preserve explicit
  uncertainty, negation and retirement markers.
- Reject L1 and L2 claims that drop the source qualifiers “assuming” or
  “已退役”, and check L2 proposals against SQLite's lexical and qualifier rules
  before application.
- Apply independently valid L2 candidates atomically while keeping evidence
  behind rejected candidates pending. Stop that day's synthesis after a partial
  commit, including after gateway restarts, so rejection cannot silently lose a
  correction or repeatedly consume the daily batch allowance. Keep strict
  grounding checks and fail conflicting or wholly rejected batches.

## 2.6.1 - 2026-09-14

The unpublished `v2.6.0` candidate was superseded before signing because its
diagnostic tests did not type-check under Deno 2.9.6. This release uses portable
timer handle types and retains the original candidate tag without rewriting it.

- Configure L1 distillation and daily L2 synthesis independently in runtime
  `moon.toml`, including models, effort, fallback, timeouts, budgets, and
  bounded custom prompts. Add strict `config init`, `show`, and `validate`
  commands without opening a database; keep L2 disabled by default.
- Add schema-8 evidence reconciliation with bounded previews, atomic apply/dry
  runs, frozen snapshots, durable leases, daily cutoff keys, and a three-attempt
  scheduler retry limit. Preserve pending evidence after failures and expose
  review reasons with source identifiers.
- Ground corrections in newer exact user evidence, preserve uncertainty and
  negation, expire temporary observations from evidence time, and merge only
  identical claims while preserving citations and lifecycle history.
- Keep expired observations out of embedding work without treating lazily
  retained indexes as corruption, and interrupt the learning worker promptly
  when the OpenClaw service stops.
- Wait for transient Moon commands as well as the embedding server to exit
  before the updater takes its rollback snapshot.
- Give every OpenClaw model helper an owner-preserving native incognito key and
  detached persistence with tools disabled. Retain OpenClaw's native Codex app
  binary/user OAuth route without reading or copying credentials. Add a separate
  opt-in native route probe and document that the current Codex backend ignores
  requested output-token limits.
- Document isolated learning rehearsals and the required database/configuration
  backup before a schema-8 deployment; preserve runtime configuration outside
  release directories. Update release schema compatibility to 6–8.

## 2.5.4 - 2026-09-07

- Quiesce OpenClaw before taking the rollback database snapshot, and persist
  switch intent before changing runtime paths or installing the skill.
- Recover interrupted updates before release fetch, preflight or same-version
  shortcuts. Preserve superseded historical journals and refuse ambiguous
  recovery; retry using the restored canonical executable after recovery.
- Reuse retained inactive releases only after verifying their signed contents.
  Stage and validate database restoration without the release archive size cap,
  preserving the candidate database and sidecars for inspection.
- Pin updater and adapter storage commands to explicit database paths so ambient
  environment overrides cannot redirect isolated checks or configured runtimes.
- Report the correct default `~/.moon/bin/moon` canonical path in JSON version
  diagnostics, and honour explicit `--home` paths ahead of `MOON_HOME`.
- Scrub quoted credential fields and escaped values in embedded JSON and config
  text. Historical evidence remains immutable and is not rewritten.
- Commit learning batches atomically, including confirmations, supersessions,
  citations, indexes and embedding work. Reject numeric substring matches and
  compare complete values without rounding long identifiers.
- Isolate worker callbacks by child process, survive delayed events after a
  timeout, and clear pending requests after pipe failures.
- Require real-binary retrieval and SQLite retry tests in CI using a synthetic
  temporary runtime. Unconfigured local integration tests are explicitly
  ignored.

## 2.5.3 - 2026-09-07

- Implement OpenClaw 2026.9.2's fenced, durable accepted-turn contract so
  Discord and other transcript-backed sessions select Moon instead of degrading
  to the legacy context engine.
- Commit accepted user/final-answer evidence with a SHA-256 advancement identity
  in Moon's existing atomic SQLite transaction. Retried or concurrent commits
  cannot duplicate evidence or repeat automatic learning. Storage failures
  remain queued by OpenClaw, including when retrieval fails open.
- Learn only from the host's closed, accepted turn range. Heartbeats, disabled
  learning, and turns without a visible answer have no durable Moon effect.
  Model-based extraction remains best effort after evidence commits.
- Add boundary, retry, conflict, and real SQLite lost-acknowledgement tests.

## 2.5.2 - 2026-09-06

- Fix JSON output for pinned updates: `moon update --version 2.5.2 --json` now
  selects the target release instead of printing the installed version. Root
  version reporting follows Clap's parsed command, so option values cannot
  accidentally trigger it.
- Document `--version=2.5.2` for older updater recovery, avoiding the old JSON
  argument-scanning bug while keeping the update pinned.

## 2.5.1 - 2026-09-06

- Require OpenClaw 2026.9.2 or newer for its detached model-session contract;
  signed release manifests enforce this minimum before an update can apply.

- Forward approved update consent to OpenClaw's non-interactive gateway stop,
  and provide a temporary recovery helper for older installed Moon updaters.
- Record gateway restart intent before shutdown and quiesce a running candidate
  before rollback restores the prior release and database. Preserve recovery
  evidence if rollback cannot stop the candidate safely.
- Reject retired provider-routing settings during preflight before gateway
  downtime, and include local compaction settings in the safe rollback snapshot.
- Use OpenClaw's current `runEmbeddedAgent` capability and give each learning or
  compaction model attempt a detached in-memory session instead of reusing the
  live conversation transcript or requesting unsupported file-backed sessions.
- Honour cancellation without starting fallback, reject partial/error model
  results, exclude reasoning and commentary payloads, and respect the host's
  compaction identifier policy and task working directory.

## 2.5.0 - 2026-08-23

- Added the optional `moon-local` OpenClaw compaction provider, which generates
  summary text through an exact provider-qualified model with thinking off and
  no implicit model-chain fallback while OpenClaw retains transcript safety and
  rollback.
- Corrected OpenClaw embedded-runner routing to use `thinkLevel` for model
  effort and disable reasoning-output streaming explicitly.

## 2.4.2 - 2026-08-23

- Corrected the one-time Keychain-to-GitHub secret transfer so the binary
  generic-password item's existing hexadecimal representation is not encoded a
  second time.

## 2.4.1 - 2026-08-23

- Added a manually approved GitHub Actions production-release workflow that
  builds all four native compatibility archives, assembles and signs the
  canonical manifest, verifies it through Moon's embedded trust root, and
  refuses to overwrite an existing release.
- Made release signing portable across macOS and Linux by accepting one bounded
  hex-encoded Ed25519 seed over standard input, while retaining the dedicated
  macOS Keychain as an interactive signing and offline recovery option.

## 2.4.0 - 2026-08-22

- Replaced the Codex-specific model and authentication chain with
  provider-neutral primary/fallback routing through OpenClaw. Moon inherits
  OpenClaw's primary model and first fallback by default, with optional
  `primaryModel` and `fallbackModel` overrides in `provider/model` form.
- Routed both models through OpenClaw's embedded runner so their independent
  reasoning levels are enforceable, defaulted both to `off`, and made invalid
  primary structured output eligible for fallback.
- Removed the `moon auth` command, isolated Codex credential store, and legacy
  `codexProvider`, `codexModel`, `codexReasoning`, `learningModel`, and
  `learningReasoning` plugin settings.
- Added bounded provider-error handling so neither credentials nor arbitrary
  remote response bodies are printed when model routing fails.

## 2.3.2 - 2026-08-13

- Fixed post-migration validation to ask the newly installed Moon binary for
  health, so an older updater never interprets a newer database schema itself.
- Added a transactional-update regression that proves post-switch health comes
  from the target binary.

## 2.3.1 - 2026-08-13

- Fixed native updates from schema 6 to schema 7 by publishing the complete
  signed transition range instead of only the post-migration schema.
- Made release schema compatibility bounds mandatory operator inputs and added
  regression coverage so future schema-changing releases cannot silently use an
  incorrect default.

## 2.3.0 - 2026-08-12

- Added schema-7, local-only context metrics with opaque request IDs, latency,
  result and packet counts, OpenClaw injection state, bounded human review
  labels, learning/embedding/compaction event counts, redacted export, summary
  percentiles, and dry-run-first retention.
- Replaced the passive memory improvement checklist with an executable 3-7 day
  evaluation protocol and explicit privacy, interpretation, and closure rules.

## 2.2.1 - 2026-08-12

- Preserved the established multilingual E5 embedding identity while using the
  portable ONNX Runtime pin required by the four-platform release matrix, so
  existing v2 databases continue hybrid retrieval without re-embedding.
- Made v2.2.1 the recommended one-time bootstrap release and added a live
  read-only compatibility canary before runtime mutation.

## 2.2.0 - 2026-08-12

- Added the native signed `moon update` transaction with strictly read-only
  checking, verified download limits, platform/schema/version policy, owner-only
  locking and journals, isolated candidate validation, consistent backup,
  versioned atomic switching, OpenClaw readiness gates, and automatic verified
  rollback.
- Added crash recovery across every journal phase, corrupted and unsafe archive
  rejection, shadowed-executable and downgrade refusal, active-lease and
  insufficient-space preflight, bounded subprocess/network behavior, and
  credential-excluding OpenClaw snapshots.
- Expanded release generation to the four supported macOS/GNU targets and
  introduced the native update layout.

- Added offline JSON version identity with Git, build-target, executable,
  canonical-path, bundle-format, and clean/dirty provenance.
- Kept plain `moon --version` exactly backward compatible and added isolation
  tests proving both version modes operate without creating Moon storage.
- Added strict canonical outer release and inner bundle manifests, bounded
  Ed25519 signature-set verification, an embedded production public trust root,
  and Keychain-backed interactive release signing.
- Added deterministic compatibility-set archive tooling with candidate
  provenance checks, fixed metadata, per-file hashes, overwrite refusal, and CI
  generation on macOS and Linux.

## 2.1.0 - 2026-08-08

- Added a canonical Moon v2 AI-agent skill and a multi-day observation plan for
  recall, correction, redundancy, packet density, and compaction quality.
- Removed completed status and dated benchmark reports; retained the reusable
  release canary, migration guide, and performance methodology.
- Refreshed the public repository, package, plugin, issue, and contribution
  metadata for the local-first Moon v2 architecture.
- Pinned the RustSec audit action to its upstream Node 24 migration, removing
  the deprecated action-runtime warning.
- Documented explicit binary-resolution checks for installation, operation, and
  release validation so a legacy Cargo binary cannot run against a newer Moon
  database schema.

## 2.0.0 - 2026-07-29

Moon v2 formally replaces the v1 QMD/watcher architecture with the
production-validated SQLite-native engine. The command, runtime root, and
OpenClaw context-engine id are now consistently named `moon`.

- Added local multilingual E5 embeddings with distinct query/document paths,
  tokenizer-safe subsegment pooling, and no API-key dependency.
- Added a private persistent stdio worker so OpenClaw gets warm hybrid queries
  without a port or separately installed daemon.
- Added schema v6 priority queueing, bounded retry/backoff, dead-letter status,
  automatic post-turn draining, source-kind coverage, and explicit exclusion of
  raw evidence vectors.
- Added one-call batch distillation and lexical inflection, Unicode, and bounded
  typo tolerance for active-memory recall.
- Guarded explicit compaction by harness ownership after a real Codex canary
  proved OpenClaw 2026.7.1-2's generic fallback can summarize populated
  transcripts as empty.
- Created the isolated Moon Rust project.
- Added a single canonical SQLite store with WAL, migrations, structured memory,
  runtime state, FTS5, statically linked vectors, and hybrid retrieval.
- Added a deterministic offline embedding provider for vector plumbing tests.
- Added read-only legacy import, shadow comparison, health, backup, FTS rebuild,
  re-embedding, export, and benchmark commands.
- Added isolation, migration, security, and performance contracts.
- Added immutable, secret-scrubbed session evidence and exact memory citations.
- Added canonical-key distillation, idempotent confirmation, explicit
  supersession, and stale-memory filtering.
- Added bounded context packets that prioritize pinned summaries, combine
  lexical/vector recall, deduplicate memory chunks, and include cited evidence.
- Added a workflow-first explanation of evidence, durable memory, context
  assembly, correction, backup, and integration boundaries.
- Added schema v5 lifecycle invariants, immutable revision identities, and
  single-transaction evidence/distillation writes.
- Fixed active-memory filtering before FTS ranking and reserved context capacity
  for query-relevant recall when many summaries are pinned.
- Added owner-only runtime, backup, and export permissions on Unix.
- Made health read-only and non-creating, with foreign-key, lifecycle, citation,
  FTS, and failed-embedding checks.
- Added leased embedding jobs, model locking, retry diagnostics, requeue
  protection, finite-vector validation, and bounded batches.
- Expanded secret scrubbing, structured JSON errors, bounded inputs, expired
  memory export filtering, and explicit untrusted-data context rendering.
- Added migration rollback, concurrency, supersession restoration, retrieval
  saturation, permission, redaction, queue, health, and CLI regression tests.
- Separated imported `legacy-memory` documents from canonical structured
  `memory` rows and added adaptive lexical fallback without regressing the
  normal fast FTS path.
- Added a bounded, source-cited reference lane so imported legacy documents can
  contribute context without being mislabeled as reviewed canonical memories.
- Added a separate OpenClaw context-engine adapter with fail-open retrieval,
  native OpenClaw compaction ownership, unit tests, and isolated-profile
  validation.
- Fixed chunk byte offsets around trimmed Unicode content and added
  backward-compatible citation repair for already imported databases.
- Added strict OpenClaw, Moon, then local Codex authentication resolution.
  Removed the direct OpenAI API-key embedding route so model credentials have
  one owner-controlled path.
- Kept byte and line citations exact when a context-budget boundary truncates a
  reference or evidence quote.
- Promoted the validated SQLite runtime to `~/.moon`, installed Moon as `moon`,
  activated the `moon` OpenClaw context engine, and retired the legacy watcher
  and plugin while retaining a dated read-only rollback bundle.
- Relocated imported source URIs to the retained legacy runtime so exact
  citations remain navigable after promotion.
- Added automatic completed-turn evidence capture and conservative Luna-medium
  durable-memory distillation to the OpenClaw adapter.
- Added greeting suppression, empty context packets, named-entity relevance
  anchors, a smaller default packet budget, and weak relaxed-match rejection.
- Added exact evidence-substring, numeric-entailment, confidence, importance,
  and explicit-correction gates before automatic memory writes.
- Prevented an assistant's recalled answer from becoming circular confirmation
  evidence for the same active memory.
- Delegated manual and overflow compaction to OpenClaw's native runtime instead
  of returning an unsafe no-op from the non-owning context engine.
- Added stdin-only turn and proposal payloads plus an isolated OpenClaw session
  replay tool that does not send channel messages.
