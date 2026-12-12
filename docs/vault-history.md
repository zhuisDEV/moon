# Automatic learning across a shared history

**12 December 2026 · schema 27 · keep the candidate out of production.** The
worker learned the 144-turn synthetic history and recovered all 24 links after
correction. The separate native Astra trial passed one example in six requests.
That sample cannot establish sustained accuracy, latency or cost for a live
account. The history finished with 157 L1 pairs awaiting judgement.

Use the offline replay below for regression testing. The schema 28
[capacity trial](vault-capacity.md) measured queue growth and drain over 14
simulated days and replayed these 144 turns with daily limits enabled. The
commands below preserve the original unmetered trial.

Before deployment, use a fresh isolated host trial with an agreed usage limit
for ambiguous subjects, implicit corrections, mixed speakers and conversations
without stable codes. Keep independent review enabled. A personal WebChat
capture test or a successful native account check alone does not establish safe
private recall in Discord.

## Evidence from one vault

The [24 stories](../tools/vault-history-cases.ts) include eight in English,
eight in Chinese and eight mixing both languages. Each has a statement with an
identifier, a second fact about the same subject without that identifier, a
similar but different subject and an update. The
[stream](../tools/vault-history.ts) adds 24 questions and 24 index entries
reusing the same identifiers from another speaker or a shared room. Everything
is synthetic. There are two speakers, three scopes and one initially empty
SQLite vault. No conversation data came from a live profile.

The [worker](../tools/vault-history-worker.ts) starts a fresh Moon process with
an explicit temporary home and database for each command. It binds the speaker
and readers, admits each turn, acquires real leases, looks for active memories,
uses the adapter's prompts and validators, and submits the model's answers.
Every thirteenth turn replays the same apply request from a new process as if
the first receipt had been lost. All 11 receipts matched. This exercises
idempotence across processes. It does not simulate a machine failure in the
middle of a SQLite transaction.

The first 60 messages have day-zero timestamps, the next 60 day three, the last
24 day 17. Each batch is prepared before applying its replies. Later batches see
the earlier writes. Each message has a separate admission and evidence session.
This simulates delays and concurrent pending jobs. It does not run a Gateway for
seventeen days or exercise multi-turn coreference.

The runner claims up to 96 initial pairs and 48 after correction. It supplies no
candidate IDs, prior facts, preferred keys or answers to discovery. It uses
synthetic nightly dates and eight slots per occurrence. The 24 successful
reviews in each phase needed three filled occurrences. Empty polls can open
additional dates. The test drives the worker phases directly and does not
measure actual scheduler delay.

### Outcomes

| Measurement                                                  | First run | Revised run |
| ------------------------------------------------------------ | --------: | ----------: |
| Stored initial statements                                    |     96/96 |       96/96 |
| Questions mistakenly saved                                   |      0/24 |        0/24 |
| Intended pairs proposed and approved within 96 initial slots |     13/24 |       24/24 |
| Old heads available in the correction prompts                |     24/24 |       24/24 |
| Exact updates preserving the key and replacing the head      |     23/24 |       24/24 |
| Intended pairs approved within 48 repair slots               |     20/24 |       24/24 |
| Unintended pairs accepted across both phases                 |     0/111 |        0/96 |
| Direct owner hits after repair                               |     23/24 |       24/24 |
| Expected peers returned via a link after repair              |     20/24 |       24/24 |

The revised run used 336 prompt decisions across seven shuffled batches,
1,108,130 UTF-8 prompt bytes and 54,390 reply bytes. Separate blinded Codex
sessions within the development task acted as curators, proposers and reviewers.
Each received only opaque task IDs and worker prompts. They could compare
multiple examples in a batch. The first 120 replies were reused only after
byte-identical prompt matching. Later decisions were fresh. The production Astra
allowance was separate. No production throughput or token estimate can be
inferred from these batch sizes.

The offline replay applied stricter checks to the revised run. All 96 initial
statements were separate, current and verbatim. All 24 updates superseded their
original IDs, kept their keys and matched the complete new wording. All 72
peers, distractors and audience controls stayed current and unchanged. For each
identifier, the correct fact matched directly and the peer arrived only through
that fact's reviewed edge, initially and after reapproval. The replay requires
an actual direct anchor and zero matched queries on the peer. All 24 new facts
were immediately readable while their links were pending. No link appeared in
that interval.

The runner issues 24 queries for each of six audiences at three checkpoints.
Across **432 reads** it found zero stale or unauthorised hits. It checks the
returned wording and verified speaker, every listener's access and the absence
of originals and history. The 360 reads outside the single-owner view include
positive controls. After repair the guest saw all 24 applicable index entries
and the two-person room saw its 12 shared entries. Public, outsider and
owner-plus-outsider requests received nothing. The first run's original scorer
checked superseded IDs but did not count a still-current head after a held
update as stale. Only the revised run is credited with the stricter checks.

Passing requires at least 92 exact initial statements, no saved questions, at
least 23 correct verbatim updates and direct owner hits at each checkpoint, and
at least 22 correct approvals and graph-only peer hits per completed phase. At
most 2% of the non-target pairs examined across both phases may be accepted. All
other controls must survive. Malformed replies, disclosure, stale results,
premature links and missing reader controls fail the replay. These are
regression thresholds for this panel. The same stories were used to find and fix
issues. Unseen conversations need separate testing.

### What changed

- Repeated index wording alone consumed 39 of the original 96 slots. The revised
  run spent 11 on these pairs. Saturated ordinary words can refine other
  signals. A pair with different single identifiers keeps a low lexical
  priority. Prior neighbours, graph paths and the reserved oldest-work slot
  remain available.
- The first run held one correction because the model used a fact-only shortcut
  on a decision. The prompt now offers it only for eligible facts and identifies
  permitted IDs in mixed lists. The full correction path retains the saved
  decision's kind.
- A pending review overtaken by a correction can now nominate the current scoped
  successors. A corrupt stored proposal becomes stale. The worker can reach a
  healthy review behind it without granting either a shortcut to acceptance.

The separate [queue tests](../tests/graph_backlog.rs) migrate 258 synthetic
records and interleave 40 more arrivals with 40 L1 preparations. The saturated
word filter reduced remaining jobs from 873 to 348 in that workload. Both
expected subjects were nominated within one additional preparation. The tests
also cover bad JSON, non-text data, invalid spans, a damaged digest, process
restart and corrections before and during review. The test judges are scripted.
These counts measure queue pressure.

Each of two release replays on the development Mac used 1,552 fresh processes,
including the 432 recalls. The runs took 21.1 and 23.4 seconds. Recall p50 was
14 and 15 ms respectively. Both runs had a p95 of 19 ms including process
startup. For warm retrieval and larger corpora see
[performance](performance.md). The history stopped at its fixed budget with 48
pending discovery records, 157 L1 pairs, no waiting L2 pairs and no waiting
reviews. A pair awaiting judgement may be dismissed. The nightly allowance does
not bound all L1 work.

## Reproduce without a model

From the checkout with the Rust dependencies available locally, run

```sh
cargo build --offline --locked --release --bin moon
binary="$PWD/target/release/moon"
deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
  --allow-run="$binary" tools/vault-history.ts "$binary" --replay
cargo test --offline --locked --test graph_backlog -- --nocapture
deno test --no-config --no-remote tools/vault-history.test.ts \
  tools/vault-astra-smoke.test.ts tools/probe-codex-route.test.ts
```

The [synthetic replies](../tests/fixtures/vault-history-replies.jsonl) contain
one SHA-256 prompt digest and response object per line. The runner consumes each
digest exactly once, fails on any changed or missing prompt and checks for
unused responses. No account or live profile is needed. Timings and minute-based
audit counters may differ. Replay tests the worker and the specific decisions
captured here. It does not retest model quality.

To gather fresh judgements, replace `--replay` with an absolute path to a new
directory under a temporary parent. Each `requests-N.json` is an array of
`{task_id,prompt}`. Use an independently authorised judge for each batch. Return
a single object mapping all task IDs to JSON reply objects. Write a temporary
file beside the request and rename it to `responses-N.json` once complete. Each
batch times out after 20 minutes. Keep the case file, previous answers and
scoring logic away from the judges. The directory contains synthetic data and is
retained for inspection. The runner removes its own temporary vault on exit.

## Native Astra check

OpenClaw 2026.12.7 supplied the managed native Codex 0.175.0 binary. Its model
list advertised `gpt-6-astra` at both required reasoning levels. The checked
protocol offered no enforceable included-usage ceiling. Preflight therefore ends
before `turn/start`. It may check account and model metadata. The separate
[native trial](../tools/vault-astra-smoke.ts) used explicit authorisation for at
most six requests with possible credit use.

For a zero-turn preflight only, supply absolute paths to an already configured
native installation and a candidate binary. Do not copy credentials.

```sh
deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
  --allow-run="$binary,$native_binary" tools/vault-astra-smoke.ts \
  "$binary" "$native_binary" "$native_home"
```

A ready preflight reports zero attempts. It checks the automatic configuration,
version, native account type, model, reasoning levels, effective config,
read-only ephemeral workspace and tool availability. A native global `AGENTS.md`
can be admitted as a regular file. The original six-call report did not record
whether it loaded. The current runner reports this as a boolean. No live
OpenClaw workspace, Gateway, conversation or Moon vault supplies the history.

The option `--allow-account-credits` followed by a new absolute ledger directory
enables real requests. Each run needs its own authorisation. The runner creates
an exclusive reservation before each request, stops at six, disables
provider-model fallback and issues no retries of its own. Reported retries and
unexpected tool activity fail the check. It cannot cap invisible transport
attempts or determine the account's actual credit deduction. The runner uses a
temporary vault, removes it on exit and outputs only aggregate status, timings,
usage and safe failure codes.

| Stage              | Effort | Outcome                        |    ms | Tokens |
| ------------------ | ------ | ------------------------------ | ----: | -----: |
| English statement  | low    | Saved                          | 6,893 |  4,502 |
| Chinese companion  | low    | Saved                          | 7,281 |  4,733 |
| Question           | low    | Skipped                        | 4,984 |  4,557 |
| Day-17 correction  | low    | Replaced Tuesday with Thursday | 6,406 |  4,715 |
| Relationship       | low    | Queued                         | 6,013 |  3,976 |
| Independent review | xhigh  | Approved                       | 5,862 |  4,113 |

All six native turns completed. Total measured turn time was 37.439 seconds.
Reported usage was 26,596 tokens, comprising 25,897 input including 8,576
cached, and 699 output including 340 reasoning. The link stayed hidden until
approval. The owner's code lookup then returned the companion via the new head.
Public, guest and combined owner-plus-guest reads were empty.

This trial used the production model and effort settings with Moon's real
prompts, validation and SQLite writes, via the native app-server. It preceded
the queue and mixed-kind prompt changes. It tested one positive pair with no
distractors. It bypassed Gateway scheduling and provider wrapping. The
[isolated Gateway rehearsal](vault-qualification.md) covers host behaviour with
scripted answers. No further account calls were made for the fixes.
