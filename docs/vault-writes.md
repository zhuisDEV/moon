# Agent writes and recoverable learning

Moon supports private saves and corrections in its SQLite vault from schema 22.
Use a matching binary and adapter in a temporary OpenClaw profile for testing.
The built-in context engine (`legacy`) supports the write tool.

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

## Recall in a personal draft

Allow `moon_private_search` and `moon_private_read` for the intended agent. Use
a dedicated personal Gateway whose trusted proxy allows exactly one email
identity, bound to its sole active personal profile. In Control UI, create a
fresh, unshared draft owned by that person. Keep the context engine on its
built-in setting and configure the Moon binary and home as for writes.

1. Ask a question about a saved decision. The agent searches with
   `moon_private_search({"query":"rehearsal seal"})`. Each match identifies a
   current revision and includes a short excerpt.
2. The agent passes the revision to `moon_private_read({"reference":"…"})`. The
   record contains the current wording and a source quotation. Cite
   `record.citation.reference` in the answer.
3. After a correction, search again. A superseded revision yields a null exact
   read. The chat tool accepts exact revision references. The trusted local CLI
   also accepts a stable `moon:memory:` reference to follow an explicit write to
   its current head.

The adapter binds the request to the admitted human message, host profile and
private destination. SQLite checks current ownership and original evidence
before returning a record. Search covers the reader's own supported memories.
Direct matches come first. If there is room among the five results, a literal
match can also bring in a related record through one independently reviewed
link. Fuzzy matches and identifier searches never expand. For a bilingual
lookup, search the distinctive name, open both the alias and the current terms,
and cite both sources. Ask for clarification if the name could refer to several
suppliers. For a claim based on several messages, the quote comes from the most
recent supporting utterance. An explicit save or correction retains its own
receipt. The original source and any claim depending on it remain subject to
withdrawal. The reply and tool results enter the private conversation history.
Sharing that history later can disclose the delivered wording.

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
two distinct source citations. A fresh draft searched Moon, opened the returned
revision and delivered the random corrected identifier with the citation from
the correction receipt. Replaying the original input events returned duplicate
acknowledgements and queued no L1 work. The generic HTTP route searched public
records and denied all three private tools.

By default, the writer and recall model are local scripted fixtures. To run one
fresh recall chat on Sol with authorised account credits, use the same Gateway
and binary paths plus the absolute Codex plugin, executable and signed-in home
paths. The writer remains local. The native process uses a temporary Codex home
with access to the selected account's sign-in.

```sh
deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
  --allow-run="$vault_node,$vault_moon,$codex_bin" --allow-net=127.0.0.1 \
  tools/vault-writes-probe.ts --allow-account-credits \
  "$pilot_native_codex_home" "$codex_plugin" "$codex_bin" \
  "$vault_node" "$vault_launcher" "$vault_moon"
```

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
