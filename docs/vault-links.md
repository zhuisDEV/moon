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

## Worker and evidence

Use a matching candidate binary and plugin in a temporary profile. Keep
`plugins.slots.contextEngine` set to OpenClaw's built-in `legacy` engine.
Configure an explicit `moonHome` and set the Moon plugin's `learningEnabled` to
`true` to start vault maintenance. An ordinary chat turn can answer without
consulting the graph. The worker uses the existing L1/L2 model routes and the
`[learning.l2]` settings in the vault's `moon.toml`.

- L1 judges straightforward, explicitly evidenced links. Similar wording
  nominates a pair for review. It cannot establish a link. Ambiguity,
  qualification, disagreement and inference go to L2.
- Set L2 `enabled`, `daily_at` and IANA `timezone` to choose a local nightly
  cutoff. `max_batches_per_day` bounds relationship pairs per local date.
  Outstanding work can resume after restart. A repeated wall-clock hour shares
  one date key. Each admitted pair has bounded proposer and reviewer attempts.
  L2 can also run with L1 disabled.
- Nightly proposals require a fresh, separate, tool-free reviewer. It compares
  the exact proposal with both originals. Work can be accepted, rejected or
  deferred. Hashes, byte-checked citations, leases and current versions fence
  stale responses. A repeated original cannot corroborate itself. Replacing,
  withdrawing or losing an original hides affected links at read time.
- For external sources and topics, use the owner-authorised extraction or
  compilation tool. With explicitly enabled plugin learning and enabled L2,
  these tools enrol newly submitted proposals for independent nightly review.
  The local CLI equivalent is `--allow-model-review` on `submit`. Previously
  submitted operator-only jobs keep their original review authority. The
  independent pass compares the exact proposal with complete current originals
  within 64 KiB, including inherited topic premises. Held proposals remain
  available for operator review. Generated source material cannot independently
  support automatic acceptance. Up to four knowledge proposals can enter this
  separate review per local date. A failed call can be retried on a later night.
- `moon --home <temporary-home> --json learning status` reports pending L1
  pairs, pending L2 pairs, proposals awaiting a reviewer and the most recent
  allocated night. Local stored receipts carry the review disposition.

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
