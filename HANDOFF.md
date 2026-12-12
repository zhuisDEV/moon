# Moon developer handoff

**12 December 2026 · 2.10.0 · schema 28**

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
[temporary vault](docs/getting-started.md#try-moon-in-a-temporary-vault) and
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
| Local suites at PR #28    | 506 Rust tests, 229 adapter tests and 58 development tool tests passed. Both long simulations passed separately.                        |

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

## Bilingual discovery follow-up

The [offline experiment](docs/vault-capacity.md#bilingual-identifier-discovery)
reproduced a missed match for `RM-728`. Discovery now preserves complete codes,
including underscores and codes beside Chinese text. All eight cases passed in
both directions before and after correction. Four were held out during
development. Keep these as regression cases and reserve fresh conversations for
any further tuning.

The [three-session trial](docs/vault-judgement.md#three-session-supplier-trial)
reproduced two further misses. Full Chinese questions can now find a named
subject. The private read for a reconciled claim selects the latest supporting
message regardless of citation insertion order. Searches can follow one current,
independently reviewed link. An ambiguous speaker reference remains a reason to
ask for clarification.

## Release and deployment

The [six-request Astra trial](docs/vault-history.md) covered one synthetic case.
Its allowance is spent. The blind supplier trial used separate Codex sessions
and synthetic evidence. Before a live deployment, qualify the intended model
route in isolation with an agreed budget for quality, latency and cost. Follow
the [release procedure](RELEASE.md) and rehearse
[upgrade and rollback](docs/vault-qualification.md#upgrade-and-restore) with the
exact package. Keep the live profile and its backups separate.
