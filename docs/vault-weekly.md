# Weekly vault review

The development vault can reorganise categories and refine topic interpretations
in the background. The answering agent keeps using its regular OpenClaw tools.
Weekly review is disabled by default and uses the configured L2 model route and
reasoning effort independently of the nightly L2 switch. The
[automatic preset](learning.md#automatic-learning-and-graph-maintenance) enables
both. Weekly selection follows current reviewed links and excludes stale
neighbours, including originals withdrawn since the last review.

## Run a rehearsal

Point the development plugin's `moonPath` at the matching binary, `moonHome` at
an initialised temporary vault, and set its `learningEnabled` to true in the
rehearsal profile. Keep the built-in context engine selected. In that vault's
`moon.toml`, set the local schedule and limits. This example enables the worker
with the default Sunday schedule.

```toml
[learning.weekly]
enabled = true
weekday = "sunday"
at = "04:00"
timezone = "Australia/Sydney"
batch_size = 8
max_batches = 4
max_model_calls = 8
```

Moon fixes the local occurrence, cutoff and spending limits in SQLite. It
selects changed records, neighbours and a rotating sample of older records. Each
batch contains one scope. The worker selects complete category groups when they
fit. Topic proposals need original source texts, including inherited sources.
The worker omits ineligible evidence and defers oversized packets. A fallback,
retry or independent review consumes a model call. A pending review can resume
at the next occurrence if this week's budget is exhausted.

## What Moon can change

- Create or rename a category, merge existing categories, or split one into
  disjoint parts that together contain every original member. Historical names
  and references resolve to eligible successors. Each change records its reason
  and the revisions on which it depended.
- Replace the interpretation blocks in a topic. Each block names direct inputs
  from the existing topic definition. The compiler checks their citations
  against the originals. Quoted facts, disagreements and open questions survive
  a refinement. A generated explanation cannot count as independent evidence.
- An empty or equivalent change set records an unchanged result. For a real
  change a separate, tool-free reviewer checks the exact proposal. SQLite
  rechecks current revisions, original evidence and the proposal fingerprint,
  then commits the entire set in one transaction. A replayed acknowledgement,
  expired lease or Gateway restart cannot apply that set a second time.

## Read and audit a result

An agent can call `moon_browse` with a name, old name or a `moon:cat:`
reference. Each page contains up to five categories, with publication references
and short excerpts for their members. To page forward, repeat the query with the
returned `next_after` as `after`. Open the original with `moon_read` before
citing it. A search for an old category can yield multiple current categories
after a split. Current evidence and publication visibility govern both ends of
that lookup, even when the worker is stopped. A generated label or explanation
can reflect any original the model saw, so withdrawal of a record in the same
review packet can hide it. Only declared topic premises can supply citations.

Operators can inspect the same temporary vault locally.

```sh
moon --home "$vault_home" --database "$vault_home/state/moon.sqlite" --json learning weekly-status
moon --home "$vault_home" --database "$vault_home/state/moon.sqlite" --json vault category-history --scope "$scope" --reference "$category"
```

The status reports model calls, batches, dirty records, work awaiting an
independent verdict, size deferrals and the number of accepted operations. It
contains no memory text. Category history shows revisions, successors and
available original locators. Topic history records the reason for a weekly
revision. Source deletion previews include affected weekly work and derived
revisions. The [scoped audit bundle](vault-audit.md) lets a reviewer follow the
same revisions offline.

## Qualify the stock OpenClaw path

Use the shell variables and `vault_probe` helper from the
[public vault rehearsal](public-vault.md#reproduce-on-the-stock-gateway).

```sh
vault_probe tools/vault-weekly-probe.ts "$vault_node" "$vault_launcher" "$vault_moon"
```

The rehearsal seeds five synthetic publications, two separate handover
categories and a broad Atlas category. A local scripted model requests the
regular browse and exact-read tools through a stock Gateway. The scheduled
proposer and independent reviewer then merge the handover categories and split
the Atlas material into ocean and optical calibrations.

| Question                | Originals found before | Originals found after | Expected |
| ----------------------- | ---------------------: | --------------------: | -------: |
| Station handover        |                      1 |                     2 |        2 |
| Atlas optics            |                      0 |                     1 |        1 |
| Cedar inventory control |                      1 |                     1 |        1 |

The probe checks the exact publication identities, both successors of the old
Atlas reference, the change count and replay after a Gateway restart. Rust
integration tests separately challenge an overbroad topic with conflicting
originals, including one inherited through a parent topic. The scripted model
makes the workflow repeatable. Judgement quality on an individual operator's
collection requires separate evaluation.

On 10 December 2026 the OpenClaw 2026.12.7 rehearsal recorded one proposal, one
independent approval, two committed operations and zero additional edits after
restart. In separate ordinary-turn trials with weekly processing off, both
launch orders passed the 100 ms budget. Across two sets of 60 matched turn
pairs, the largest increase in p95 was 3.2 ms to first text and 5.0 ms to
completion. These timings describe the isolated host with a local provider.
