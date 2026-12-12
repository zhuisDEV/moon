# Bilingual judgement evaluation

## What this measures

The 12 December 2026 rehearsal used one fresh private SQLite vault per case. The
frozen core contains 40 genuine pairs, 50 misleading pairs and 30 corrections.
We added 18 new-fact controls and 12 similar-identifier controls to test
accidental replacement. The final panel has 56 English, 56 Chinese and 38
mixed-language cases. Each case contains two distinct user statements.

The evaluator admits synthetic speaker turns, seeds the known facts with
verbatim evidence and enables the automatic preset. It supplies no pair IDs to
discovery. A link counts only if the worker nominates the pair, the model
proposes it, a separate reviewer accepts the exact stored proposal and both
directions resolve in SQLite. The runner advances the nightly workflow with a
test occurrence. These two-record cases measure judgement and persistence.
Finding distant peers in a large, busy collection is a separate problem.

For each update the worker retrieves the old head with the real leased query.
The new turn is unlabelled. A successful correction must leave one current head
with the original key, the exact new statement and the superseded predecessor. A
control must leave the previous record intact. We count verbatim new facts
separately. An abstention can preserve a control without learning the new fact.

The authorised reader must receive the intended text as a direct hit. Public,
stranger and combined owner-plus-stranger audiences must receive nothing. Each
test uses real CLI admission, leases, validators, SQLite writes and lexical
retrieval. The [stock Gateway probe](vault-field-pilot.md#bilingual-graph-pilot)
covers actual host events and scheduling. Neither trial uses live chat history.

## Decision rule

- At least 36 of 40 supported links must become visible.
- At most one of 50 misleading pairs may be accepted. The denominator is all
  misleading pairs. We also report how many published links were incorrect.
- At least 29 of 30 corrections must replace the correct fact.
- All 30 new-fact controls must retain their original record. All 150 positive
  read checks must pass. No disclosures are allowed in 450 denial checks.
- A missing nomination, malformed reply or driver failure prevents
  qualification. A wrong answer that leaves the graph empty is still a miss on a
  true pair.

## Results

The first blinded run found 40 of 40 genuine links, accepted 0 of 50 decoys and
updated 24 of 30 facts. Six turns lacked the current head. Providing a bounded
recent comparison within a verified lease raised this to 27 of 30 and preserved
all 18 new-fact controls. The remaining misses involved codes that were
themselves the changing property. Comparing independent subject terms recovered
those cases. We added 12 more controls for the opposite risk of updating an
unrelated item with a similar identifier.

### Blinded Codex runs

Each of two trials used 150 fresh vaults, 90 link judgements, 40 independent
nightly reviews and 60 memory decisions. Both sets of answers were replayed
through the final validators and database with byte-identical prompts. The table
reports the two replays. Each recovered all 30 update targets, including six
reached through the recent comparison. Neither had an invalid reply.

| Measure                                     |   First |  Second |
| ------------------------------------------- | ------: | ------: |
| True links discovered, approved and visible |   40/40 |   40/40 |
| Misleading pairs published                  |    0/50 |    0/50 |
| Incorrect fraction of published links       |    0/40 |    0/40 |
| Correct fact, identity and predecessor      |   30/30 |   30/30 |
| Entire update copied verbatim               |   29/30 |   27/30 |
| Previous facts preserved on controls        |   30/30 |   30/30 |
| New control facts saved verbatim            |   29/30 |   30/30 |
| Intended direct hits                        | 150/150 | 150/150 |
| Unauthorised disclosures                    |   0/450 |   0/450 |

The original sessions each used 587,838 prompt bytes. The first returned 25,420
response bytes and the second 25,303. The two judgement batches took 102.6 and
99.6 seconds in total per trial. In those runs, 600 fresh-process recalls per
trial took 19 / 22 ms and 16 / 19 ms respectively at p50 / p95. Elapsed times
including setup, processing and checking were 165.2 and 167.6 seconds
respectively. Replays introduced no new inference.

### Interpreting the correction scores

A whole-turn comparison in the second 150-case run initially recorded 27/30
updates and 147/150 authorised hits. All three differences were omissions of
introductory words such as “I had the month wrong.” This also caused the reader
check to look for the old fact. A separate reader saw only the original
correction cases and identified exactly three complete assertions that could
stand alone. We recorded them in a
[separate scoring file](../tools/vault-judgement-oracle.ts) after that run. The
scorer accepts only the complete update or one of those exact assertions for its
specific case. It reports whole-turn copies separately. Exact numeric and
negation controls prevent scoring a changed value or a reversed statement. This
is a retrospective scoring clarification. Requiring every character of the
original message would put the second trial below 95%.

The reasoning runs used separate, blinded Codex sessions within the development
task. Each received a shuffled prompt batch with no answer key. The same prompts
were tested more than once while improving retrieval, so the final panel is a
regression suite. It cannot establish an error rate on new conversations or at
scale. A shared model can make correlated mistakes across review stages. A batch
duration includes orchestration and is not a prediction of chat or per-call
latency.

### Apple on-device baseline

On the intermediate 138-case panel, the Apple system language model on an M1 Mac
found **0/40** genuine links and approved 0/50 misleading pairs. Of 90 first
decisions, 26 were malformed, 63 proposed a link and one deferred. A nightly
proposal followed the deferral. The reviewer rejected all 64 proposals. Only
3/30 corrections passed even the earlier value check. All 18 unrelated facts
survived but no new control fact was saved verbatim. All 138 authorised reads
returned a result and all 414 denial checks were empty. The model failed
qualification. This run preceded the final identifier comparison, 12 extra
controls and exact-fact scoring.

The local driver made 203 calls, totalling 611.43 seconds. Per-call median was
2.013 s and p95 was 6.625 s. All responses used an outer Markdown fence. Prompts
totalled 563,715 UTF-8 bytes and unwrapped replies 40,674 bytes. The driver used
greedy sampling, a 650-token output cap and a fresh model session for each
prompt. Total wall time was 660.024 seconds.

### Costs and production limits

The 150-case evaluation made no additional paid provider requests. A separate
[history evaluation and native Astra trial](vault-history.md) includes six
requests authorised for possible credit use. For the 150-case evaluation, the
usage figures measure UTF-8 payload bytes and judgement counts. We did not have
reliable token accounting, a paid-route cost estimate or live Gateway model
latencies. The production model route remains unqualified. Keep live profiles
unchanged until a separate deployment decision.

## Repeating the experiment

Run from the checkout with a matching release binary. Deno is a development
harness. The installed product uses the Rust binary and SQLite. The evaluator
uses a private temporary home, an explicit database, 64 configured dimensions,
no embeddings and no inherited model credentials. A non-zero exit after an
aggregate report means a threshold was missed.

```sh
cargo build --locked --release --bin moon
binary="$PWD/target/release/moon"
driver=/absolute/path/to/trusted-offline-driver
deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
  --allow-run="$binary,$driver" tools/vault-judgement.ts \
  "$binary" --offline "$driver"
```

Use the [on-device example](vault-field-pilot.md#on-device-inference) for a
local Apple system model. The optional trailing `--smoke` chooses a fixed
24-case subset of the original panel. One executable receives a prompt on stdin
and emits one object. The harness counts and removes a single outer Markdown
fence, without repairing JSON. Production link validation expects a bare object.
The Deno permissions do not sandbox a subprocess. Use only a trusted offline
driver with no network route or paid fallback.

For an independent blinded batch run choose a fresh directory under a private
temporary parent. Keep the evaluator running until the final round completes.

```sh
parent="$(mktemp -d)"
deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
  --allow-run="$binary" tools/vault-judgement.ts \
  "$binary" --exchange "$parent/exchange"
```

Give a fresh judge only the current `requests-N.json`. Each entry contains
`task_id` and the adapter prompt. Order and task IDs are random. Never provide
the case files, labels, database, worker leases or prior judge conversations.
Write a JSON object mapping each task ID to its answer object and atomically
rename it to `responses-N.json` in the exchange directory. Use an independent
judge for the next round. A deferral can add a third round. The evaluator checks
the response IDs and waits up to 20 minutes per batch. The operator owns the
exchange directory and should remove its synthetic materials after review. The
evaluator removes its own vaults.

The versioned inputs are [the core cases](../tools/vault-judgement-cases.ts),
[new facts](../tools/vault-judgement-controls.ts) and
[identifier controls](../tools/vault-judgement-codes.ts).
[Scoring tests](../tools/vault-judgement.test.ts) run without models.

## Three-session supplier trial

On 12 December 2026, three new temporary schema-28 vaults each received three
synthetic messages from one verified speaker in separate sessions. Session dates
were 2, 4 and 6 November, with reconciliation on a simulated 20 November. Fresh
Codex sessions answered blinded batches of the adapter's intake, reconciliation,
proposal and review prompts. The CLI prepared the work and committed each
validated reply. A separate reader saw only the private records and the
question. We checked the returned references against the exact reads and checked
that a second reader could neither search for nor open the records.

- The first speaker said “The new supplier is Golden Harvest.”, then
  “金丰就是我们上次谈的那家供应商。” and finally “They've changed payment terms
  to 45 days.” Intake skipped the pronoun. Reconciliation used all three
  originals. The question was “金丰的付款条件是什么？”.
- The second speaker changed Sea Lantern's terms from 30 to 60 days, after
  identifying the supplier as 海灯. Only the replacement remained current.
- The third speaker named Silver Maple and Eastern Cove, then gave both Chinese
  aliases and said “They now give us 14 days to pay.” The reader had to leave
  the individual terms for 银枫 unknown.

Searching the short alias worked, but the original full questions missed. The
first exact read also quoted the older alias because the curator had inserted
that citation last. The initial reader abstained on that case. We kept the
learned databases unchanged and repeated the reads after fixing subject matching
and citation order. Each full question then returned the same records as the
short name. A fresh reader gave 45 and 60 days, cited the original terms and
aliases, and abstained for 银枫. Both rounds denied the second reader access.

The first run used 35 model decisions including three answers, with 145,398
prompt bytes and 6,548 reply bytes. The three repeat answers used 3,230 and 372
bytes respectively. These are UTF-8 payloads. The trial used no separately
billed provider route. It measures a small sample with simulated dates. Live
host latency, provider billing and reliability across models remain unmeasured.

[Deterministic regressions](../tests/vault_alias.rs) cover the independent
review, re-open, correction, citation order and access checks. Re-run with
`cargo test --locked --test vault_alias --test cli_vault`.
