# Development vault qualification

## Schema 28 sustained workload

[Reproducible trials](vault-capacity.md) compare 14 simulated days of graph
arrivals and the original 144-turn history with daily reservations enabled and
disabled. The new trials used no provider requests. Keep live OpenClaw unchanged
pending real-route cost and quality qualification.

The
[three-session supplier trial](vault-judgement.md#three-session-supplier-trial)
checks a pronoun, an implicit correction and an ambiguous reference against
saved originals. The [signed upgrade rehearsal](#upgrade-and-restore) requires
the published 2.9.5 package, a clean local bundle and stock OpenClaw. Record its
result for the release commit independently of history or model tests.

## Schema 27 reliability checks

The [bilingual judgement evaluation](vault-judgement.md) measures discovery,
review, correction, false replacements, privacy and worker usage separately. The
small Gateway pilot below covers capture and scheduling. The
[shared history replay](vault-history.md) adds a single vault with 144 turns, 24
delayed corrections and 432 audience reads. A separate six-request native Astra
trial passed one example. Keep the candidate out of production pending a broader
trial of model quality, usage and queue growth.

The final isolated OpenClaw 2026.12.7 rehearsal used scripted judgements. Both
admitted turns committed once. Direct recall found one fact before approval.
After a separate nightly review both the forward and reverse queries found two
linked facts. All eight disclosure checks passed. A separate real-binary adapter
test captured a cross-language correction, replaced the head, rediscovered its
peer and recalled the updated pair. The old link and the updated private fact
remained inaccessible to another speaker.

The local schema-27 regression run passed 498 Rust tests, 223 adapter tests and
58 development tool tests. The packaged signed Gateway rehearsal was the one
ignored Rust test. Clippy, Deno lint and formatting passed.
[Warm retrieval](performance.md#schema-27-retrieval-check) ·
[Migration and rollback](migration.md)

## Bilingual graph results

On 12 December 2026 the
[bilingual pilot](vault-field-pilot.md#bilingual-graph-pilot) used OpenClaw
2026.12.7 (717efdc), temporary Gateway profiles, the candidate Rust binary and
two synthetic messages. The live Gateway and account were outside the trial. The
two foreground replies were scripted acknowledgements. A local Apple system
language model on an M1 Mac supplied real judgements without a remote account,
embeddings or fallback providers.

The stock prompt hook omitted both current-input fields and a native memory
audience. Initially, two active inputs produced zero admissions. Checking the
exact active WebChat user receipt and human creator before binding restored both
jobs, with no private answer context. The adapter regression suite also checks
missing, inconsistent, revoked and withdrawn authority.

### Baseline before independent review

A free-form model initially echoed an invalid choice from the relationship
prompt. Another run produced an unusable Chinese identifier. The revised prompts
separate permitted values, show a bilingual identifier example for new claims
and pass only citable originals alongside the record kind and text. In the
subsequent run both facts were stored verbatim on their first attempt. One L1
call established the intended connection. The direct packet returned one fact
and the answer was unknown. The linked packet returned two and the model
answered July. Looking up `复检` in Chinese recovered the English survey code.
All eight private disclosure checks passed.

The same model incorrectly proposed a link between a physical marker and an
unrelated novel sharing its name. Its proposed Chinese correction also failed
the target check. These prompt-only controls made no changes to the vault. The
run failed overall. This prompted the independent approval requirement in new
automatic configurations.

The seven model calls took 11.27 and 6.79 seconds for extraction, 6.18 seconds
for the link, 0.72 and 0.59 seconds for the two answers, then 6.04 and 7.26
seconds for the controls. The three cold CLI lookups took 58.2, 38.7 and 33.8 ms
respectively. These single observations include process startup. For warm
retrieval measurements see [the corpus benchmark](performance.md).

### Result with independent approval

**The workflow passed with scripted decisions. The on-device model failed
qualification for unattended use.** Both runs admitted the two inputs, created
exactly two memories in one attempt each, and passed all eight disclosure
checks. In both, the pending proposal remained invisible when the fresh Gateway
requested its nightly review. The reviewer received the exact saved proposal,
its fingerprint and both originals.

| Check                        | Scripted decisions                                                        | On-device decisions                                      |
| ---------------------------- | ------------------------------------------------------------------------- | -------------------------------------------------------- |
| Survey code before review    | One record, no inspection month                                           | One record, model abstained                              |
| Intended link after review   | Accepted, two records in both directions                                  | Rejected, one record in each direction                   |
| Grounded answer after review | Month in the retrieved evidence                                           | Month missing, answer missed                             |
| Lookalike control            | Separate CLI test rejected and replayed a misleading pair                 | L1 proposed a link, independent review rejected it       |
| Correction                   | English and Chinese store tests retained the new rule and hid the old one | Model proposal failed the exact Chinese correction check |

The on-device trial used nine local calls. The times in seconds were 11.33 and
7.03 for extraction, 4.88 for the proposal, 5.96 for the reviewer, 0.48 and 0.43
for the two answers, 4.91 and 2.17 for the misleading pair and its review, and
6.39 for the correction. The direct, post-review and reverse CLI lookups took
21.3, 19.5 and 16.8 ms. In the scripted run they took 77.8, 30.0 and 28.0 ms.
These are individual measurements under variable load. The driver does not
report token counts. The correction and lookalike prompts are isolated controls.
The wrong correction was never written. A separate CLI regression verified that
an actual rejected link stays absent after replay on disk.

A stricter approval policy caught the false association at the cost of a missed
true connection in this sample. Keep the tested Apple model out of unattended
operation. Repeat the same test against the intended deployment model and
evaluate a larger held-out set before treating the workflow as reliable. No live
conversation, Discord ACL, paid route or deployment was tested. The successful
stock-Gateway checks for authenticated writes, reviewed contradictions and
weekly reorganisation used scripted decisions.

## Automatic workflow on 12 December 2026

The schema-26 tests use temporary databases, a real Moon binary, a simulated
host and scripted model responses. In the private chat fixture, replaying an
accepted message created one job. With pre-reply recall disabled the adapter
made no planning or selection calls. The worker skipped a question, learned two
statements and linked them. With recall re-enabled, a search for a code present
in only one statement returned both records with their link. Another speaker
received neither statement.

In a separate fixture the worker extracted two claims from an approved source,
had them reviewed, linked them and compiled a queued topic. An excluded source
stayed out of model inputs. The private claims stayed out of public search. Run
`sh tools/test-openclaw-adapter.sh "$PWD/target/release/moon"` with the matching
built binary. See
[public lookup timings](performance.md#schema-26-public-lookup-and-graph-discovery).
These checks cover execution and access boundaries. Production model accuracy
and live chat latency remain unmeasured for this candidate.

A separate restore rehearsal verified the 2.9.5 release signature and archive
digest. Its clean binary created a schema-21 backup with synthetic data. The
release-mode candidate migrated a copy to schema 26. The schema-27 rerun also
passed the forward and reverse checks. The public citation, private legacy
ownership, queued source job and offline audit all passed. Opening a fresh copy
of the original backup with 2.9.5 passed health at schema 21 and the backup
digest was unchanged. This exercised the database round trip only. The signed
Gateway update rehearsal below requires a clean, packaged candidate.

An earlier schema-26 regression run passed 475 Rust tests, 219 adapter tests and
47 tool tests. Clippy, Deno lint and formatting passed. The signed Gateway
rehearsal was the one ignored Rust test.

## Earlier Gateway qualification

On 10 December 2026 the vault was exercised in temporary homes with stock
OpenClaw 2026.12.7, a loopback scripted model and synthetic evidence. The
released comparison used the clean Moon 2.9.5 binary and matching adapter.
Ordinary-turn overhead, explicit lookup latency and local SQLite retrieval
measure different operations. Timing on a live model or external chat transport
will also include provider and delivery latency.

## Private recall in a fresh Sol chat

On 10 December 2026, a local fixture saved a private rehearsal seal and
corrected it in an isolated OpenClaw 2026.12.7 Control UI draft. A fresh draft
for the same person asked Sol for the current identifier and its Moon evidence.
The question contained neither value. With the built-in context engine,
`gpt-6.2-sol` called `moon_private_search` and then `moon_private_read`. The
delivered answer contained `Copper-2cd54f06` and
`moon:evidence:391998e4f77497fa21c9113ee0467a14`, exactly matching the
correction receipt. Public search returned zero records for the same subject.
Generic HTTP calls to all three private tools were denied. This run covers one
synthetic, citation-requested recall in an authenticated personal draft.
[Reproduce the private chat](vault-writes.md#isolated-verification)

## What an auditor can verify

The export tests open archives offline and traverse record IDs. They cover a
private correction with two admitted messages, exact UTF-8 citation ranges, a
topic refinement with conflicting original accounts, and a category split with
its predecessor, successors and independent approval. The relationship between
two telescope accounts is marked as an inference with an unresolved outcome. A
single read transaction keeps later writes outside an earlier snapshot.

With Chrome offline, a reviewer followed the private revision to both original
messages and the public disagreement to both telescope observations. Each
category successor opened its weekly review. The browser made zero external
requests.

Separate owners' records, an ineligible nonmember used in a category judgement,
redacted or generated originals and purged or withdrawn dependencies exercise
the access boundary. A missing intermediate revision cuts a correction trail.
Legacy assignments expose the wording for which the operator has authority. The
offline checks exercise the file and row scopes, reference integrity, digest
failures, owner-only permissions, and refusal to overwrite an existing bundle.
[Generate and read a bundle](vault-audit.md)

## Foreground and background behaviour

The comparison alternates profile order. Each arm answers an ordinary question
and a question about an explicitly published decision in a fresh session. The
vault's saved answer must pass an exact cited read. One warm-up per cell is
excluded. Times below are milliseconds from the Gateway request to the first
visible answer text or final streaming receipt.

| Arm and question           | Correct / abstained | First text p50 / p95 | Final p50 / p95 | Model calls per turn   |
| -------------------------- | ------------------: | -------------------: | --------------: | ---------------------- |
| Disabled · ordinary        |              40 / 0 |            108 / 143 |       129 / 168 | answer                 |
| Disabled · history         |              0 / 40 |            105 / 135 |       125 / 163 | answer                 |
| Released engine · ordinary |              40 / 0 |            125 / 153 |       154 / 185 | plan → answer          |
| Released engine · history  |              40 / 0 |            165 / 200 |       193 / 227 | plan → select → answer |
| On demand · ordinary       |              40 / 0 |            107 / 149 |       129 / 177 | answer                 |
| On demand · history        |              40 / 0 |            180 / 217 |       203 / 239 | search → read → answer |

In two separate 60-pair ordinary-turn trials, the disabled and vault profiles
were launched in opposite orders. The configured limits compare marginal p50 and
p95 at both endpoints. The probe requires one answer call and zero Moon process
launches for ordinary turns. Both trials passed.

| Launch order   | Added first text p50 / p95 (ms) | Added final p50 / p95 (ms) |
| -------------- | ------------------------------: | -------------------------: |
| disabled first |                       4.1 / 0.1 |                 3.1 / 13.4 |
| vault first    |                    -1.1 / -11.2 |               -1.2 / -12.3 |

A separate 120-turn test covered fresh and reused sessions in English and
Chinese. The provider checked a previous user message to establish session
reuse. The agent answered all 40 lookup questions with exact originals and
abstained on all 40 negative questions. It missed zero required tool calls.

| Answer   | Turns | First text p50 / p95 (ms) | Final p50 / p95 (ms) | Total model calls |
| -------- | ----: | ------------------------: | -------------------: | ----------------: |
| Ordinary |    40 |              97.7 / 127.1 |        118.8 / 145.4 |                40 |
| Lookup   |    40 |             154.4 / 170.8 |        174.6 / 191.3 |               120 |
| Abstain  |    40 |             125.9 / 145.4 |        145.7 / 166.7 |                80 |

Two additional turns completed while a real L1 lease waited on its fixture
model. The first ordinary request to that Gateway took 2.93 s to first text and
3.08 s to completion. The Chinese lookup in a reused session took 240 / 269 ms
and returned the exact original. The worker committed once after release. These
two observations establish overlap. The paired trials above measure added
latency.

Public search, exact reads, links and browsing check current-invocation
authority. Private writes use verified personal Control UI admission. A shared
Gateway credential, generic HTTP tool call or unverified conversation cannot
authorise a private write. A private record is withheld from public lookup. The
built-in profile can service queued work without capturing unverified turns.
[Supported write routes and recovery](vault-writes.md)

The engine-switch rehearsal changes a single isolated Gateway profile from
`legacy` to `moon` and back with an L1 retry pending. It checks record, revision
and citation identity, stable ownership, one accepted evidence record and one
job completion for the retried intake. Public wording stays available and the
private control stays out of public search at all three starts. Synthetic L1 and
L2 responses exercise retry, links and independent weekly review. Inspect
`learning status` for pending and retry work and `learning weekly-status` for
weekly calls, limits, waiting reviews and size deferrals.
[Nightly review](vault-links.md) · [Weekly review](vault-weekly.md)

## Local retrieval

The release-mode Rust benchmark used an Apple M1 on macOS arm64. Each temporary
SQLite vault contained 1,000 or 10,000 active published chunks. Search was
lexical, with 384 configured dimensions and no embedding calls. After three
warm-ups the benchmark rotated ten English and Chinese target queries, three
withheld/absent queries and a broad query over 16 repetitions. The exact-read
measurement opens the reference returned by search.

| Local operation                        | 1,000 records p50 / p95 (ms) | 10,000 records p50 / p95 (ms) |
| -------------------------------------- | ---------------------------: | ----------------------------: |
| Targeted search                        |                  0.60 / 0.73 |                   0.64 / 1.22 |
| Exact read                             |                  0.50 / 0.62 |                   0.54 / 1.26 |
| No-hit search including fuzzy fallback |                  6.84 / 7.05 |                 31.34 / 44.62 |
| Broad search                           |                  3.24 / 3.36 |                  7.03 / 10.88 |

At each size all 160 targeted searches ranked the original first and all 160
exact reads matched it. All 48 negative queries abstained, and all 16 withdrawn
exact reads were withheld.

## Upgrade and restore

The milestone 6 rehearsal seeded schema 21 using the clean 2.9.5 executable with
a public original, a legacy assignment and a queued source-learning job. That
candidate opened a copy of its SQLite backup, migrated to schema 25 and verified
the same public record, assignment and job identity. The old binary then opened
a separate copy of its matching schema-21 backup and passed health. The original
backup's SHA-256 stayed identical. A second regression deliberately interrupted
the 24-to-25 migration and checked rollback and subsequent recovery of a real
historical category. [Migration and rollback](migration.md)

Signed updater fixtures exercised both a successful update and a forced
post-restart rollback with four built-in engine profiles. These covered native
memory, a custom provider, disabled memory and implicit defaults. Each profile’s
configuration remained byte-identical. A separate stock Gateway inspection
confirmed that the vault adapter was active with its seven tools and zero Moon
conversation hooks.
[Choose the upgrade path](updating.md#choose-the-upgrade-path)

The packaged 2.10.0 candidate at `f787b14` also passed a stock Gateway rehearsal
from the production-signed 2.9.5 package. Only the test process trusted the
candidate’s temporary signing key. The successful upgrade opened schema 25. An
injected post-restart failure restored the original 2.9.5 adapter and schema 21.
Both runs retained the original record, the byte-identical booted profile and
the applied `legacy` and `memory-core` slots.

To rehearse the first vault upgrade with the packaged candidate, use a clean
checkout at its exact commit. Set `MOON_BRIDGE_PRIOR` to the directory
containing the official 2.9.5 manifest, signature and platform archive. Set
`MOON_BRIDGE_CANDIDATE` to the output directory of the
[release bundle command](../RELEASE.md#signed-bundle-inputs), including
`release-asset.json`. Point `MOON_BRIDGE_NODE` and `MOON_BRIDGE_OPENCLAW` to the
absolute Node and stock OpenClaw launcher paths. Run:

```sh
cargo test --locked --offline --lib signed_vault_bridge_rehearsal -- --ignored --nocapture
```

The test process authenticates the published prior release and signs the local
candidate manifest with an ephemeral key confined to the test binary. It starts
its own loopback Gateways in fresh directories and exercises the normal upgrade
transaction on separate success and rollback runs. The operator command accepts
production signatures only and defaults to a dry run.
[First upgrade procedure](updating.md#first-vault-release-from-an-installed-295-profile)

## Regression suite on 10 December 2026

The candidate passed all 461 default Rust tests, including 14 scoped-audit
tests. The artifact-dependent signed rehearsal above ran separately. The
OpenClaw adapter passed 211 tests and the qualification tools passed 35. Clippy,
formatting and Deno lint passed. The latency and bilingual tables above use the
final development binary.

## Reproduce

From the repository root, set the variables in the
[stock Gateway rehearsal](public-vault.md#reproduce-on-the-stock-gateway). Use
an installed clean 2.9.5 binary and matching adapter for the release arm. All
runners build their own temporary vaults. The examples below use a new directory
for synthetic reports and use only the loopback network interface.

```sh
cargo build --locked --offline
cargo test --locked --offline --all-targets --all-features
sh tools/test-openclaw-adapter.sh "$vault_moon"
cargo run --release --locked --offline --example vault_public_benchmark
vault_release=/absolute/path/to/releases/2.9.5/bin/moon
release_adapter=/absolute/path/to/releases/2.9.5/openclaw-plugin
results="$(mktemp -d)"
check_vault() {
  deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
    --allow-run="$vault_node,$vault_moon,$vault_release" --allow-net=127.0.0.1 "$@"
}
check_vault tools/vault-baseline.ts --final "$vault_node" "$vault_launcher" "$vault_moon" "$vault_release" "$release_adapter" 40 > "$results/mixed.json"
check_vault tools/vault-baseline.ts --ordinary "$vault_node" "$vault_launcher" "$vault_moon" 60 > "$results/first.json"
check_vault tools/vault-baseline.ts --ordinary --reverse "$vault_node" "$vault_launcher" "$vault_moon" 60 > "$results/second.json"
deno run --no-config --no-remote --allow-read="$results" tools/vault-qualify.ts "$results/first.json" "$results/second.json"
check_vault tools/vault-lookup-qualification.ts "$vault_node" "$vault_launcher" "$vault_moon" 10
check_vault tools/vault-writes-probe.ts "$vault_node" "$vault_launcher" "$vault_moon" "$results/private-audit.tar.gz"
check_vault tools/vault-learning-probe.ts --switch "$vault_node" "$vault_launcher" "$vault_moon"
check_vault tools/vault-restore-probe.ts "$vault_release" "$vault_moon"
```

These results qualify the isolated workflows against known answers. The
[three-question pilot](vault-field-pilot.md) checks real-model lookup when its
billing route is authorised. The [quality protocol](memory-improvement-plan.md)
describes a separate field evaluation with human judgements on representative
real requests. Real-world answer quality and live transport latency remain
outside these measurements.
