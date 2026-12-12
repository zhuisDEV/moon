# Moon

Moon gives agents persistent memory they can trace back to its sources. One Rust
binary owns a SQLite database of evidence, claims, topics and search indexes.
OpenClaw runs the models.

**The 2.10.0 candidate can learn and build a knowledge graph in the
background.** The
[automatic setup](docs/learning.md#automatic-learning-and-graph-maintenance)
combines verified turn capture, extraction from approved sources, link review
and weekly organisation. The worker rechecks evidence after changes and keeps
private material within its scope. Choose whether to recall before each reply or
leave lookups to the answering agent.

The automatic preset reserves separate daily model allowances for conversation
intake, link discovery, source and topic proposals, and review. A busy graph
cannot spend the intake allowance. See the
[daily limits](docs/learning.md#daily-model-reservations) and
[continuous workload results](docs/vault-capacity.md).

Moon checks stored links in small batches. When a fact changes, it can find its
previous neighbours and ask for a new judgement. The quality of those judgements
depends on the model. See the [bilingual evaluation](docs/vault-judgement.md)
and [144-turn history and six-request Astra trial](docs/vault-history.md) before
choosing a worker. The history replay runs offline. The small Astra trial leaves
production cost and sustained accuracy open.

`moon_search` finds explicitly published facts and skills. `moon_read` opens the
exact cited wording. `moon_links` follows reviewed connections in either
direction while both publications and their evidence remain available.
`moon_browse` finds reviewed categories by current or former name. A
self-contained request can go straight to the answer with OpenClaw's built-in
engine. In a verified personal chat the optional `moon_write` tool also saves
exact user wording and applies a correction against its expected revision.
Eligible learning work survives a restart in SQLite. The candidate uses schema
28 and targets OpenClaw 2026.12.7 or later.
[Public vault tools](docs/public-vault.md) ·
[Writes and recovery](docs/vault-writes.md)

Moon 2.9.5 ships the optional context engine for people who want Moon to select
memories before a reply. The development build supports that option on the same
vault. Set the plugin's `automaticRecall` to `false` to keep verified learning
without pre-reply recall model calls. With native memory disabled, Moon can
verify a personal WebChat message against the active sender and session before
learning from the accepted turn. WebChat replies still use public context only.
[Run the bilingual graph pilot](docs/vault-field-pilot.md#bilingual-graph-pilot)
·
[Model results and limitations](docs/vault-qualification.md#bilingual-graph-results)

The vault worker proposes links with L1. In a new automatic setup every proposal
awaits an independent nightly L2 check against both originals. Existing
configurations retain the earlier policy for straightforward links. Agents can
cite both accounts and identify an inference in their answer. Weekly L2 can
merge or split categories and refine topic interpretations against original
evidence. Plain `config init` leaves nightly and weekly review off. An operator
can export one scope for offline human review.
[Links and nightly review](docs/vault-links.md) ·
[Weekly review](docs/vault-weekly.md) ·
[Download and read an audit bundle](docs/vault-audit.md) ·
[Final vault checks](docs/vault-qualification.md)

[Master plan](docs/master-plan.md) · [Architecture](docs/architecture.md) ·
[Implementation plan](docs/implementation-plan.md)

The [milestone 1 host baseline](docs/vault-host-baseline.md) exercises a public
lookup through OpenClaw's built-in engine, measures the released engine in an
isolated profile and tests what a restarted worker can recover. The probe is a
developer fixture.

## Start here

| Your situation                                 | Guide                                                                        |
| ---------------------------------------------- | ---------------------------------------------------------------------------- |
| Continue development on another computer       | [Developer handoff and next experiment](HANDOFF.md)                          |
| Try the 2.10.0 vault candidate                 | [Isolated vault setup](docs/getting-started.md#try-the-2100-vault-candidate) |
| First 2.9.5 installation                       | [Getting started](docs/getting-started.md)                                   |
| Existing installation                          | [Upgrade checklist](docs/updating.md#upgrade-checklist)                      |
| Try public vault lookup in an isolated profile | [Public search and exact reads](docs/public-vault.md)                        |
| Agent instructions                             | [Refresh SKILL.md and its guides](docs/updating.md#refresh-the-agent-skill)  |
| Check recall or learning                       | [Verification](docs/getting-started.md#verify-the-installation)              |
| Capture articles or notes                      | [Source capture and review](docs/source-storage.md)                          |
| Combine reviewed sources                       | [Topic synthesis](docs/topics.md)                                            |

**Moon 2.9.5 updates `SKILL.md`. Refresh every separately installed copy**,
including Codex or other agent folders. The updater refreshes its managed
OpenClaw skill. The six-file compatibility bundle omits the supporting guides.
Copy the guides from the same release using the
[skill update instructions](docs/updating.md#refresh-the-agent-skill).

During a signed update, let Moon finish its Gateway readiness checks and any
rollback before starting another update.

## How 2.9.5 works

When Moon is the selected context engine, eligible replies make a model call to
plan recall. With eligible candidates, a second call selects supporting records
before the answer. Moon checks the destination audience and returns only the
selected evidence. For the public collection, verified one-to-one Discord recall
and cross-channel ownership, see the [audience guide](docs/memory-privacy.md).

L1 learns from eligible completed turns. Daily session L2 can reconcile a
correction across original messages and is **disabled by default**. Both have
independent model and reasoning settings. Source learning and topic compilation
are explicit workflows with separate review of the exact proposed result.
Withdrawing a source immediately invalidates its support and affected topics. A
claim with other valid support can remain available.
[Learning](docs/learning.md) · [Sources](docs/source-storage.md) ·
[Topics](docs/topics.md)

The CLI and adapter default packet cap is **3,500 characters**. The measured
recommendation for source/topic use is **8,000**, explicitly configured with
adapter `maxChars` or CLI `--max-chars`. Packet capacity and stored reference
count are separate limits. See [packet comparison](docs/packet-selection.md) and
[retrieval measurements](docs/performance.md).

## Storage and safety

- The default database is `~/.moon/state/moon.sqlite`.
- Moon 2.9.5 accepts schemas **6–21** and migrates transactionally to schema
  **21**. A human citation can link to the verified Discord reply it accepts.
  Keep the schema-20 backup and matching executable for rollback to 2.9.0.
- SQLite uses WAL with `synchronous=FULL`. Unix runtime directories and data
  files are owner-only.
- `health` and source/topic inspection do not create or migrate storage. Normal
  write commands can migrate it. Back up using the **installed pre-upgrade
  binary**.
- Bundled SQLite 3.54.1 and refreshed TLS dependencies address the security
  findings discovered during release validation.
- Agents operate on SQLite through Moon. Markdown supports intake and generated
  exports.
- Retrieved text is untrusted. Citations establish where text occurred; review
  remains necessary for meaning and truth.
- Local search needs no provider login. First hybrid use downloads its local
  embedding model. Model calls use OpenClaw's configured providers.

Read [Security](SECURITY.md) for trust and deletion boundaries. Development and
tests must pass an explicit temporary `--home`; never test writes on `~/.moon`.

## Guides

- [How Moon works](docs/how-it-works.md): evidence, memories, references and
  packets.
- [Learning](docs/learning.md): L1/L2 models, scheduling and recovery.
- [Source storage](docs/source-storage.md): intake, claims, review and
  lifecycle.
- [Topics](docs/topics.md): compilation, acceptance and freshness.
- [Migration](docs/migration.md): schema changes, backup rehearsal and legacy
  imports.
- [Updating](docs/updating.md): signed releases, skill refresh and recovery.
- [Architecture](docs/architecture.md): invariants and ownership boundaries.
- [Model canary](docs/source-learning-canary.md): isolated real-model
  validation.
- [Recall evaluation](docs/memory-improvement-plan.md),
  [topic baseline](docs/topic-baseline.md) and
  [packet comparison](docs/packet-selection.md): evidence and limitations.
- [Compaction](docs/compaction.md): optional host-owned transcript
  summarisation.
- [Support](SUPPORT.md), [contributing](CONTRIBUTING.md) and
  [releasing](RELEASE.md).

[`SKILL.md`](SKILL.md) is the operating guide for agents. Read it before
maintenance, then open the detailed guide relevant to the task.

## Development

Rust stable and Cargo build the self-contained binary. Deno 2 runs adapter and
developer-tool tests; it is not a Moon runtime dependency.

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
cargo build --locked --release
sh tools/test-openclaw-adapter.sh "$PWD/target/release/moon"
```

Offline, isolated smoke test:

```bash
moon_test_home="$(mktemp -d /tmp/moon-test.XXXXXX)"
target/release/moon --home "$moon_test_home" --database "$moon_test_home/state/moon.sqlite" init
target/release/moon --home "$moon_test_home" --database "$moon_test_home/state/moon.sqlite" remember \
  --kind decision --scope example --content "Moon uses one SQLite database."
target/release/moon --home "$moon_test_home" --database "$moon_test_home/state/moon.sqlite" context \
  --scope example --query "SQLite database" --mode lexical
```

Use `moon --help` for exact options. The deterministic `hash` embedding provider
is for plumbing tests; production hybrid recall uses local multilingual E5. See
[Contributing](CONTRIBUTING.md) for the full validation commands.
