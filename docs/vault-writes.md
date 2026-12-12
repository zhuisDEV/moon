# Agent writes and recoverable learning

The development build adds private saves and corrections to the SQLite vault in
schema 22. Use a matching candidate binary and adapter in a temporary OpenClaw
profile. The built-in context engine (`legacy`) supports the write tool.

## Save and correct a record

Allow the optional `moon_write` tool for the intended agent, for example by
adding it to `tools.alsoAllow`. Configure an explicit plugin `moonHome` and
`moonPath`. In a supported, personally authenticated OpenClaw webchat, send one
of these instructions as the original user message:

```text
Remember: The observatory calibration seal is ochre.
Correct moon:rev:<revision from the previous receipt>: The observatory calibration seal is indigo.
```

The agent calls `moon_write` with `{}`. Moon looks up the host's admitted
message for the current run and session, verifies the personal profile, and
binds the speaker and owners. The tool takes its wording, operation and expected
revision from that message. The returned `record.reference` identifies the
record across revisions. `record.revision` identifies the committed wording and
`citation.reference` identifies its evidence. Use the whole revision token when
correcting a record. A successful retry of an earlier operation returns that
operation's receipt, even if a later correction already advanced the head.

Explicit writes stay in their speaker's private scope. The tool returns opaque
references to the chat. Public `moon_search` and `moon_read` continue to expose
only explicit publications. The local operator can inspect the saved wording,
historical revisions, cited source spans and owners with
`moon --home "$rehearsal_home" --database "$rehearsal_home/state/moon.sqlite" --json vault history --reference "$record_reference"`.
A stale correction requires the user to resolve the conflict and issue a new
instruction against the current revision.

The verified write workflow uses an authenticated personal Control UI chat on
the stock Gateway. A shared Gateway login alone cannot identify a personal
author. Generic HTTP invocation, delegated or background turns, incognito
sessions and unverifiable origins cannot commit a write. The SQLite commit binds
a single request and receipt to its admitted source. If the response is lost
after commit, replaying that source recovers the receipt.

## Recover unfinished learning

For automatic intake without planning and selecting memories before each reply,
use the Moon engine with `automaticRecall: false` and `learningEnabled: true`.
The
[automatic configuration](learning.md#automatic-learning-and-graph-maintenance)
also enables nightly and weekly review. The built-in engine can resume jobs
already admitted to the vault. It cannot infer the original readers of an
arbitrary transcript.

The selected Moon engine submits verified, accepted user evidence through its
existing `commitTurn` path. The Rust recorder commits the scrubbed evidence, its
unique admission binding and any eligible L1 job in one SQLite transaction. An
explicit write records a separate disposition on the evidence and performs its
own cited mutation. Such evidence is excluded from automatic extraction.
Original assistant delivery still requires a separate, positive delivery
observation. A failed send or a model-authored response on its own cannot
establish delivered history.

With the built-in engine, set the Moon plugin's `learningEnabled` explicitly to
`true` and configure an explicit `moonHome` to drain trusted L1 intake in the
background. The service can start with pending work and needs no new
conversation. It runs on startup and then every minute, taking at most four jobs
per pass. It honours the vault's L1 model, fallback, timeout, prompt and enabled
settings. Jobs carry expiring leases. A provider failure schedules a retry. A
successful apply commits all proposals, their citations, any embedding work and
the job outcome together. A lost apply receipt can be replayed. Pre-upgrade
evidence has no L1 processing receipt and does not get requeued by migration.

In the rehearsal home, run
`moon --home "$rehearsal_home" --database "$rehearsal_home/state/moon.sqlite" --json learning status`
and inspect `l1_jobs` for pending work, retries, leases and completions. A
successful L2 reconciliation can also retire the corresponding L1 job.

**Passive capture in vault mode remains gated.** The stock Gateway's persisted
user input and completion identify who submitted it and how execution ended.
They do not establish the original reader set or prove an assistant reply was
delivered. The worker can resume evidence that was already admitted, including
after a switch from the optional engine. It does not import transcripts or
reconstruct a past audience from today's session membership.
[Host route evidence](vault-host-baseline.md#restart-and-delivery)

## Isolated verification

```sh
cargo test --locked --test cli_vault_writes --test learning_intake
cargo build --locked
sh tools/test-openclaw-adapter.sh target/debug/moon
```

The tests race independent corrections, replay writes after a lost receipt,
interrupt intake before and after commit, expire a worker lease, repeat a
successful apply, and restart a vault-only worker after provider failure. They
check the SQLite rows and cited originals as well as the returned receipts.

To exercise both workflows on the installed stock OpenClaw package, keep its
live profile separate and use the `vault_probe`, `vault_node`, `vault_launcher`
and `vault_moon` definitions from the
[Gateway test setup](public-vault.md#reproduce-on-the-stock-gateway).

```sh
vault_probe tools/vault-writes-probe.ts "$vault_node" "$vault_launcher" "$vault_moon"
vault_probe tools/vault-learning-probe.ts "$vault_node" "$vault_launcher" "$vault_moon"
```

On OpenClaw 2026.12.7 (`717efdc`), a signed-in Control UI chat issued the save
and correction twice each. It received one record identity, two revisions and
two distinct source citations. Replaying both original input events into the
selected Moon engine returned two duplicate acknowledgements and queued no L1
work. The same test profile could search public records over the generic HTTP
route, which denied the private write.

A vault-only Gateway with a deliberately failing local learning provider
answered an ordinary question in one model request. A fresh Gateway on the same
rehearsal vault recovered the pending job. The successful extraction left one
original, one memory, one citation and one queued embedding with the embedding
worker disabled for that probe. A separate service-restart test enabled
embeddings, drained work left by L1 and an explicit write with L1 switched off,
and observed zero embedding requests on the next restart with an empty queue.

Two 60-pair ordinary-turn comparisons on the same Gateway met the existing 50 ms
median and 100 ms p95 budgets. Vault minus disabled at p95 was +0.6 ms for first
text and −0.5 ms for final receipt in the first run, then −12.8 ms and −16.0 ms
with the launch order reversed. The ordinary profiles used one local
answering-model request per turn and started zero Moon processes.
[Timing method](public-vault.md#retest-against-the-ordinary-turn-budget)
