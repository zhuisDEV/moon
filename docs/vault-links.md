# Reviewed links and nightly L2

The development vault stores one relationship between two exact record versions.
An agent can follow it from either end. The public OpenClaw tool accepts the
complete publication reference returned by `moon_search` or `moon_read`.

| Field                       | Meaning                                                                                                 |
| --------------------------- | ------------------------------------------------------------------------------------------------------- |
| `direction`                 | `outgoing` starts at the requested publication. A `backlink` points towards it.                         |
| `kind`                      | `supports`, `qualifies`, `contradicts` or `related`. A related record is a navigation aid.              |
| `basis`                     | `explicit` when the originals establish the link directly, or `inferred` for a model interpretation.    |
| `disposition`               | `supported` or `unresolved`. Contradictions retain both accounts.                                       |
| `reference` and `citations` | The opposite publication and two exact quotations in edge order, with their public revision references. |

Label an inference in the answer and cite both originals. For example, if Rowan
reports seven mirrors and Bill reports eight on the same day, an agent can
report who said each number and that Moon inferred an unresolved disagreement.
The judgement supplies no basis for choosing the correct count.

`moon_links` returns up to 16 current public links, with unresolved differences
first. SQLite rechecks the endpoint versions, their cited evidence and both
publications within one read snapshot. Unknown and withdrawn references give the
same empty list. The local operator command
`vault inspect-links --scope
<SCOPE> --document-id <ID>` also supports canonical
private, source and topic records within the specified scope. The public tool
never accepts a scope or internal document ID.

## How the graph forms

New records and changes to their support wake discovery automatically. A local
index compares up to 48 scoped terms per record. Uncommon codes, English stems
and Chinese bigrams help older material surface even with a backlog. A corrected
record can find its former peers. When A links to B and B links to C, Moon can
send A and C for a new judgement. The existing links supply no proof of that
third connection.

Discovery keeps codes such as `RM-728` and `RM_728` distinct, including next to
Chinese characters. It folds ASCII case and indexes each complete code once per
record. The same scoped index helps find older correction targets. Previously
indexed records with these codes refresh as the worker revisits them. A busy
change queue can delay the idle scan. This refresh leaves the evidence, review
decisions and schema unchanged.
[Bilingual discovery results](vault-capacity.md#bilingual-identifier-discovery)

Very common words can help rank a match but cannot trigger a model job on their
own. With [daily limits](learning.md#daily-model-reservations), a term shared
with just one other record carries more weight than a repeated phrase. When both
records name a single code and the codes differ, word overlap alone cannot
nominate a pair. A previous link or a two-hop path still can. Uncapped workers
give such lexical matches low priority.
[Shared history and backlog measurements](vault-history.md)

The queue takes changes from both ends and reserves one L1 claim in four for the
oldest ready job. A visit nominates up to six compatible pairs. Idle passes
sample distant records. Capped workers compare nearby facts while a scope is
small. Afterwards they use a deterministic sample for local and distant
comparisons without shared terms. They pause speculative sampling when a pass
starts with at least 24 L1 or eight nightly pairs waiting. Uncapped workers use
the original 128 and 32 thresholds. These thresholds control new speculative
work. They never discard existing leases, reviews or decisions. Stronger matches
and graph paths still get through. Nightly admission reserves the first slot of
every four for older work. These bounds limit review costs and mean some
possible connections may go undiscovered. Inspect
`relationship_jobs.pending_discovery` separately from jobs awaiting a model.

## Periodic checks and repairs

As long as discovery runs, the worker checks up to eight stored edges once per
minute. The cursor survives restarts. Read `relationship_jobs.audit` in
`learning status` for the last pass time, cumulative edges checked and pairs
nominated. Passing this check establishes that the current evidence and cited
byte ranges still resolve. It cannot establish that the reasoning was sound.

A correction can nominate the latest scoped head with its old peers, including
when the original change notification was missed. An invalid citation can
trigger independent rechecking of an intact, fingerprinted proposal. The worker
preserves prior judgements and keeps withdrawn or unverified links hidden.
Repairs share the usual review queue and limits.

If a correction overtakes a pending or in-flight review, Moon looks for the
latest versions in the original scope and can queue a fresh proposal. It cannot
apply the previous answer to them. Before dispatch and again on submission Moon
checks the saved proposal, both quotations and the fingerprint. A damaged
proposal becomes stale and stays hidden. A preparation examines at most ten
jobs, so a run of damaged jobs may take several polls to clear.

## Worker and evidence

Use a matching candidate binary and plugin in a temporary profile. For
maintenance without automatic chat capture, keep `plugins.slots.contextEngine`
set to OpenClaw's built-in `legacy` engine. Configure an explicit `moonHome` and
set the Moon plugin's `learningEnabled` to `true` to start vault maintenance. An
ordinary chat turn can answer without consulting the graph. The worker uses the
existing L1/L2 model routes and the `[learning.l2]` settings in the vault's
`moon.toml`.

- L1 judges straightforward, explicitly evidenced links. Similar wording
  nominates a pair for review. It cannot establish a link. Ambiguity,
  qualification, disagreement and inference go to L2.
- The `config init --automatic` preset sets
  `learning.l1.require_link_review = true`. Every L1 proposal needs a separate
  nightly decision before a link can appear in either direction. This adds one
  review call to straightforward proposals within the same pair budget. A missed
  cutoff delays visibility until a future review. The plain starter and older
  configurations default to false, allowing explicit, non-derived `supports` and
  `related` links to take effect after L1. Changing the setting leaves saved
  decisions and outstanding reviews intact. A worker that started with mandatory
  review adds `--require-review` on `learning link-propose`. This preserves the
  stricter of the starting and current policies if the setting changes during
  inference.
- Set L2 `enabled`, `daily_at` and IANA `timezone` to choose a local nightly
  cutoff. `max_batches_per_day` bounds relationship pairs per local date.
  Outstanding work can resume after restart. A repeated wall-clock hour shares
  one date key. Each admitted pair has bounded proposer and reviewer attempts.
  L2 can also run with L1 disabled.
- With mandatory review, two short private facts that each reproduce one
  independent human original can use a shorter L1 reply. The model must identify
  the subject in each original verbatim. The adapter binds both full quotations
  and references before submission. This form permits only an explicit `related`
  proposal. More complex records use the full evidence format.
- Nightly proposals require a fresh, separate, tool-free reviewer. It compares
  the exact proposal with both originals. Work can be accepted, rejected or
  deferred. Hashes, byte-checked citations, leases and current versions fence
  stale responses. A repeated original cannot corroborate itself. Replacing,
  withdrawing or losing an original hides affected links at read time.
- For sources and topics,
  [enrol exact scopes](learning.md#automatic-learning-and-graph-maintenance) to
  prepare and submit eligible work automatically. The owner-authorised
  extraction and compilation tools remain available. With explicitly enabled
  plugin learning and enabled L2, these tools also enrol new submissions for
  independent nightly review. The local CLI equivalent is `--allow-model-review`
  on `submit`. Previously submitted operator-only jobs keep their original
  review authority. The independent pass compares the exact proposal with
  complete current originals within 64 KiB, including inherited topic premises.
  Held proposals remain available for operator review. Generated source material
  cannot independently support automatic acceptance. Up to four knowledge
  proposals can enter this separate review per local date. A failed call can be
  retried on a later night.
- `moon --home "$vault_home" --database "$vault_home/state/moon.sqlite" --json learning status`
  reports pending L1 pairs, pending L2 pairs, proposals awaiting a reviewer and
  the most recent allocated night. Local stored receipts carry the review
  disposition.

## Verification

Rust tests exercise the SQLite migration, original evidence, attribution,
qualified corrections, replayed and stale approvals, cross-scope isolation and
withdrawal through nested topics. Adapter tests exercise session isolation,
nightly cutoffs, skipped and repeated hours, cancellation and restart.

The stock-Gateway probe publishes two synthetic accounts into a temporary vault,
waits for the L1 deferral to commit and restarts across a real configured
cutoff. A loopback scripted model handles both nightly calls. The probe pauses
the independent reviewer and checks that an ordinary chat can finish while the
review is pending. The answering agent uses `moon_search` and `moon_links` and
returns both citations with the inference and disagreement labels. A separate
enrolled source goes through the same nightly service. Reproduce using the
`vault_probe` helper and paths in
[Public vault tools](public-vault.md#reproduce-on-the-stock-gateway).

```sh
vault_probe tools/vault-links-probe.ts "$vault_node" "$vault_launcher" "$vault_moon"
```

On 10 December 2026, two opposite-launch-order control runs on OpenClaw
2026.12.7 passed the ordinary-turn latency budget. Across the two sets of 60
paired turns the largest measured increase at p95 was 20.9 ms for first output
and 22.3 ms for final output, against a 100 ms limit. Learning was disabled in
these timing runs. The vault arm started zero Moon subprocesses for those turns.

This fixture verifies routing, grounding and answer delivery. Judgement accuracy
on a representative corpus with a production model remains a separate
qualification.
