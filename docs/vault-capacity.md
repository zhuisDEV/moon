# Continuous automatic learning

**12 December 2026 · schema 28.** The revised worker finished the tested arrival
stream without a backlog. It retained all intended current connections under the
same daily service capacity. Keep the candidate isolated for now. These trials
establish queue behaviour and attempt accounting for the tested workloads.
Production model accuracy, actual cost and capacity on uncontrolled traffic
remain open.

## A fortnight of arrivals

The [sustained workload](../tests/graph_sustained.rs) admits 16 statements per
simulated day for 14 days. The 224 statements include 140 repeated English and
Chinese filing templates, 14 private guest records reusing codes, 11 corrections
delayed by three days, three unrelated events and two genuine pairs per day. One
pair shares a code across languages. The other shares a subject name among many
records with similar wording.

Both runs use a temporary database and the same Rust worker. Each day reopens
the vault and gives the worker 24 L1 polls and eight nightly pair slots. The
fixture advances reconciliation by clearing only the two last-check times
between polls. The worker chooses the records, ordering, leases and audit
cursor. The test uses real admitted evidence and deterministic distillation. A
scripted judge recognises the intended pairs after discovery and a separate
submission approves them. No provider is contacted.

| Measure                                          | Original | Capped worker |
| ------------------------------------------------ | -------: | ------------: |
| Initial pair judgements during the 14 input days |      334 |            90 |
| Initial pair judgements including drain          |      823 |            90 |
| Peak end-of-day pending pairs                    |      325 |             0 |
| Pairs waiting after day 14                       |      322 |             0 |
| Remaining distant sampling windows on day 14     |      183 |             0 |
| Additional simulated days to drain               |       21 |             0 |
| Independent approvals including replacements     |       28 |            39 |
| Current connections visible in both directions   |    17/28 |         28/28 |
| Audience checks passed                           |    56/56 |         56/56 |

The capped worker used **89% fewer initial judgements** over the full run and
drain. Including independent approvals, total graph calls fell from 851 to 129.
These counts exclude chat extraction, session synthesis and unrelated weekly
work. The 11 extra approvals cover genuine work missed earlier. All 11
corrections received a fresh judgement. The worker made no links visible on the
authority of a previous version.

Drain requires zero pending pairs, zero unindexed changes and zero remaining
sampling windows. A single idle result is insufficient. End-of-day counts can
hide intra-day peaks. We ran both simulations at fixed capacity, with large
test-only ledger limits so the real calendar date need not change. The test
cross-checks recorded reservations against actual simulated dispatches. It
requires every current pair, all expected approvals, at most 336 initial
judgements including drain and no more than two extra days to empty.

### Why work fell

Of the 823 original initial judgements, 263 were speculative samples and 460
were low-priority word matches between different single identifiers. Lowering
priority alone postponed most of that work. Capped discovery retains graph paths
and correction nominations while skipping the lexical signal for those
mismatches. It still compares neighbours in a small scope. For a larger scope,
one hash bucket in eight selects a distant comparison and a different bucket can
sample an unmatched local neighbour. Soft pressure thresholds pause sampling.
Strong matches and repair work remain eligible. See
[graph discovery](vault-links.md#how-the-graph-forms).

The first revision used 90 initial judgements but reached only 26 current pairs.
A repeated sentence ending could still outrank a rarer name on days four and
five. Increasing the weight of terms with just one other record recovered the
missing links at the same call count. This is a regression test on the workload
that guided the change. A genuinely related pair with distinct codes or no
common terms can still be missed. Sustained high-signal arrivals above the
service rate can still build a backlog.

## Replaying the shared bilingual vault

The [144-turn history](vault-history.md) uses the real intake prompts and
validators, link proposer, independent review and recall. The two release
replays used identical messages and up to 96 initial and 48 repair slots.

| Measure                                                  |   Original | Capped worker |
| -------------------------------------------------------- | ---------: | ------------: |
| Initial pair judgements                                  |         96 |            49 |
| Repair pair judgements                                   |         48 |            27 |
| All prompt decisions including intake and reviews        |        336 |           268 |
| Pairs awaiting a first judgement at the final checkpoint |        157 |             0 |
| Changed records waiting for another index pass           |         48 |            48 |
| Exact updated heads                                      |      24/24 |         24/24 |
| Intended graph-only hits before and after correction     | 24/24 each |    24/24 each |
| Incorrect pairs approved                                 |       0/96 |          0/28 |
| Stale or unauthorised results across 432 reads           |          0 |             0 |

Both replays learned all 96 initial statements, skipped every question,
preserved the other 72 records and hid links until reapproval. The 48 changes
are endpoints woken by the final 24 approvals. Another index pass can nominate
more work. This comparison stops at the same checkpoint in both runs. Only the
fortnight trial measures complete drain.

In the capped trial, 267 replies matched earlier prompts byte for byte by
SHA-256. A fresh blinded judge in the development session dismissed one new
pair. The [supplement](../tests/fixtures/vault-history-bounded.jsonl) removes 69
previously dismissed prompts and adds that reply. The offline replay fails on a
different prompt, an unused reply or any attempted removal of a learning
decision, positive proposal or verdict. The temporary test configuration
accommodates the entire compressed history within one real day. The replay
checks each reservation against the dispatch count. No real model is called
during replay.

## Daily allowances

[Configuration and scope](learning.md#daily-model-reservations) describe the
four pools. The automatic preset reserves up to 64 calls for intake, 24 for
initial links, eight for source or topic proposals and 32 for review. This is a
starting allocation for testing. It offers no guarantee of included usage or
maximum fees. Existing homes opt in explicitly.

The [CLI tests](../tests/worker_limits.rs) check six concurrent claimants for
two remaining slots, configuration changes, independent pools, previews and
pending work across cutoffs. [Ledger tests](../src/learning/budget.rs) cover
transaction rollback and Sydney's repeated clock hour. The
[adapter tests](../assets/openclaw-plugin/daily-calls.test.ts) check admission
of automatic and explicit work, failures and fallback routes. A real-binary
adapter rehearsal runs scripted responses, restarts the worker and checks that
an exhausted allowance leaves untouched intake jobs unleased.

## Bilingual identifier discovery

The [eight cases](../tests/fixtures/graph-identifiers.json) run in separate
temporary vaults. Seven put eight unrelated records between two facts sharing a
code. One nearby pair shares no words. The cases include aliases, similar names,
a second speaker using the same wording and a change of location or instruction.
The last four cases were held out during development.

The [test](../tests/graph_quality.rs) gives each vault 24 initial polls and
eight nightly review slots per simulated day. The worker chooses the pairs. A
scripted judge recognises the intended pair and a separate scripted review
approves it. Day two replaces the right-hand fact. Queries on each side omit the
identifier so that a direct code match cannot stand in for a link.

| Measure across eight vaults                                | Before fix | Whole codes |
| ---------------------------------------------------------- | ---------: | ----------: |
| Intended pairs nominated on day one                        |        1/8 |         8/8 |
| Intended pairs nominated after correction                  |        2/8 |         8/8 |
| Held-out pairs nominated before / after correction         |  0/4 · 1/4 |   4/4 · 4/4 |
| Unrelated nominations dismissed                            |         30 |          30 |
| Initial decisions / separate approvals                     |     33 / 3 |     46 / 16 |
| Current pairs recalled in both directions across both days |       3/16 |       16/16 |
| Wrong links, stale reads or audience leaks                 |          0 |           0 |
| Extra days to drain                                        |          0 |           0 |

The comparison used the local checkout after integrating PR #28 (`be1e838`).
Splitting `RM-728` discarded both the short prefix and the numeric suffix.
Preserving whole codes added 13 useful nominations and their 13 reviews. Both
runs finished each day with zero queued decisions, unindexed changes or
outstanding sampling windows. These outcomes measure discovery and retrieval
with scripted decisions. They do not estimate model accuracy on new
conversations.

A [separate correction test](../tests/learning_corrections.rs) puts 512 newer
records after an English pickup instruction. The original lookup returned no
candidate for an implicit Chinese update. The fixed lookup returned the one
matching record and excluded the same digits with a different separator.

## Reproduce offline

Run from the repository with local Rust dependencies and Deno available.

```sh
cargo test --locked --offline --test graph_quality bilingual_discovery -- --nocapture
cargo test --locked --offline --test learning_corrections a_distant_implicit
cargo test --locked --offline --test graph_sustained -- --ignored --test-threads=1 --nocapture
cargo test --locked --offline --test worker_limits
cargo test --locked --offline --lib learning::budget
cargo build --locked --offline --release --bin moon
binary="$PWD/target/release/moon"
sh tools/test-openclaw-adapter.sh "$binary"
deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
  --allow-run="$binary" tools/vault-history.ts "$binary" --replay
deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
  --allow-run="$binary" tools/vault-history.ts "$binary" --replay --bounded
```

The normal Rust suite includes a five-day version. The two long arms run
separately to keep routine CI time down. The packaged Linux x86-64 workflow
checks both history replays. The bounded replay also fails if any pairs still
await L1, L2 or independent review at the checkpoint. Pending index work is
reported separately.
