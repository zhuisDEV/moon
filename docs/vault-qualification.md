# Development vault qualification

On 10 December 2026 the vault was exercised in temporary homes with stock
OpenClaw 2026.12.7, a loopback scripted model and synthetic evidence. The
released comparison used the clean Moon 2.9.5 binary and matching adapter.
Ordinary-turn overhead, explicit lookup latency and local SQLite retrieval
measure different operations. Timing on a live model or external chat transport
will also include provider and delivery latency.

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

The old-binary rehearsal seeds schema 21 using the clean 2.9.5 executable with a
public original, a legacy assignment and a queued source-learning job. The
candidate opens a copy of its SQLite backup, migrates to schema 25 and verifies
the same public record, assignment and job identity. The old binary then opens a
separate copy of its matching schema-21 backup and passes health. The original
backup's SHA-256 stays identical. A second regression deliberately interrupts
the 24-to-25 migration and checks rollback and subsequent recovery of a real
historical category. [Migration and rollback](migration.md)

Signed updater fixtures exercised both a successful update and a forced
post-restart rollback with four built-in engine profiles. These covered native
memory, a custom provider, disabled memory and implicit defaults. Each profile’s
configuration remained byte-identical. A separate stock Gateway inspection
confirmed that the vault adapter was active with its seven tools and zero Moon
conversation hooks. [Development updater](updating.md#development-vault-updater)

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

## Regression suite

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
