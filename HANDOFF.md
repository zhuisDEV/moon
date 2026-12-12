# Moon developer handoff

**12 December 2026 · 2.10.0 candidate · schema 28**

Continue from `main`. This is a source handoff. The last released baseline for
these tests was 2.9.5 (schema 21). Keep the candidate isolated and leave the
installed binary, live OpenClaw profile and live vault alone. All regression
data travels with Git. No private database, account, chat history or previous
build directory is needed.

## Start on another computer

Use Git, stable Rust with Cargo, rustfmt and Clippy, the platform build tools
and Deno 2 on macOS or Linux. The first build can download dependencies and the
ONNX runtime. The tests below use synthetic data without a provider or Gateway.
From a directory without a `moon` checkout, run the following in one shell.

```sh
git clone --branch main https://github.com/zhuisDEV/moon.git
cd moon
git status --short --branch
git log -1 --oneline
cat AGENTS.md
cargo fetch --locked
cargo test --locked --test worker_limits --test graph_sustained
cargo build --locked --release --bin moon
binary="$PWD/target/release/moon"
sh tools/test-openclaw-adapter.sh "$binary"
deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
  --allow-run="$binary" tools/vault-history.ts "$binary" --replay --bounded
```

For an existing clean clone, use `git fetch origin`, `git switch main` and
`git merge --ff-only origin/main` in place of cloning. Keep any local edits
intact. For a manual check use the
[temporary vault](docs/getting-started.md#try-the-2100-vault-candidate) and
specify both `--home` and `--database`. An inherited `MOON_DATABASE` can
otherwise override the temporary home.

The short run includes five simulated days. The two 14-day tests are skipped by
default. Run
[both and the original replay](docs/vault-capacity.md#reproduce-offline) when
changing discovery or queue policy. See [Contributing](CONTRIBUTING.md) for the
full build and lint checks.

## What should pass

| Check                     | Result at handoff                                                                                                                       |
| ------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| Bounded history replay    | `ok: true`, 144 turns, 96 learned, 24 corrected, 24 linked after repair, 268 prompt decisions and zero leaks across 432 reads           |
| Final model queues        | Zero awaiting L1, L2 or review. The final approvals wake 48 records for another index check.                                            |
| Fourteen days of arrivals | 224 statements, 11 corrections, 28 current links, zero pairs waiting on day 14. Initial judgements including drain fell from 823 to 90. |
| Local suites              | 506 Rust tests, 229 adapter tests and 58 development tool tests passed. Both long simulations passed separately.                        |

The [capacity report](docs/vault-capacity.md) separates queue drain from replay
checkpoints. The replay uses recorded replies matched to exact prompts. Inspect
a prompt mismatch before changing a fixture. A recorded answer cannot establish
accuracy on a new prompt. The fortnight simulation uses a scripted judge.
Neither measures live cost or general recall quality.

## Where the behaviour lives

- [Host adapter](assets/openclaw-plugin/index.js) schedules work and invokes
  models. OpenClaw's built-in engine can maintain admitted work. New automatic
  turn capture requires the Moon engine and verified audience evidence.
  `automaticRecall: false` permits learning without pre-reply model selection.
- [Learning settings](docs/learning.md#automatic-learning-and-graph-maintenance)
  cover enrolment, review and scheduling. New automatic profiles reserve 64
  intake, 24 link, 8 knowledge and 32 review attempts per local day.
  [SQLite reservations](src/learning/budget.rs) survive restarts. These are
  attempt limits. They do not cap charges. Older configurations retain their
  previous behaviour unless explicitly updated.
- [Discovery](src/relationships/review/discovery.rs) nominates scoped pairs.
  [Audit](src/relationships/review/audit.rs) checks existing links and repairs.
  The automatic preset requires independent review before a proposed link
  appears. [Retrieval](src/relationships/neighbours.rs) must respect current
  evidence, revisions and audience permissions in both directions.
- [Architecture](docs/architecture.md),
  [delivery plan](docs/implementation-plan.md) and
  [qualification](docs/vault-qualification.md) record the wider design and dated
  evidence. Migrations 26–28 cover discovery, audit and reservations.

## Next experiment

Measure discovery on an unseen bilingual conversation set before changing
ranking. Include implicit corrections, subject aliases, similar names, unrelated
speakers reusing identifiers and linked facts with no shared keywords. Reserve
some cases for a final test after tuning.

Start with two distant facts sharing only `RM-728` plus a distractor labelled
`RM-729`. Repeat with underscores and adjacent Chinese text. In
[memory.rs](src/memory.rs), `identifier_tokens` preserves separators for literal
recall while `relationship_terms` splits them. Discovery drops numeric-only
pieces. Check whether the true pair gets nominated before evaluating the model's
decision. Add regression coverage in [graph quality](tests/graph_quality.rs) and
measure false nominations as well as misses.

Compare discovery, independent approval and final recall separately at the same
service capacity. Track wrong links, missed corrections, daily backlog, drain
time and model attempts. Check both directions and require zero stale or
unauthorised reads. Preserve the existing replay and sustained-workload checks.

## Before release

The [six-request Astra trial](docs/vault-history.md) covered one synthetic case.
Its allowance is spent. Any further paid host testing needs a new budget.
Qualify a fresh isolated route for quality, latency and cost. Repeat the
[signed upgrade and rollback rehearsal](docs/vault-qualification.md#upgrade-and-restore)
on a clean schema-28 package. The earlier signed rehearsal covered schema 25.
Follow [release procedures](RELEASE.md) separately. A merge does not install,
sign or publish a release.
