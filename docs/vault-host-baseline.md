# Vault milestone 1 on OpenClaw

This is a developer rehearsal on OpenClaw 2026.12.5 and Moon 2.9.5. The ordinary
tool prototype uses the built-in context engine. A separate, temporary profile
selects the released Moon engine solely to establish the comparison. The probes
start their own processes against synthetic data.

## What the comparison measures

Use the same OpenClaw harness, loopback model fixture, Moon corpus and memory
slot in both profiles. One question can be answered directly. A second asks for
a decision recorded only in a published vault record. The answering fixture can
return the saved wording and citation only when the host supplies a selected
record. Check the final answer against the ID returned by the original SQLite
publication. The detached planner and selector use the same local endpoint.
Count each model request there.

Measure elapsed time at the streaming client from sending its request to the
first nonempty answer text, then to the final stream receipt. Use fresh
sessions, warm both profiles, alternate which profile runs first and report
ordinary and history questions separately. The loopback fixture exercises the
actual scheduling and retrieval path. It supplies no measurement of provider
inference, unscripted relevance judgements or time to a Discord user's device.

For the later on-demand candidate, use at least 40 matched warm samples per
question and the same harness and corpus. The ordinary turn must finish without
waiting on a Moon lookup or helper model call. Use an additional 50 ms at p50
and 100 ms at p95 as the local regression limits against Moon disabled, for both
first text and final receipt. These are engineering budgets for this fixture. If
repeated controls move by more than the budget, report the timing as
inconclusive and repeat under comparable load. Measure any live route
separately.

### Measured on 10 December 2026

The active OpenClaw package identified itself as `2026.12.5 (7dea2a3)`. Moon
reported clean release `2.9.5` at `10e13d4`. The runner checked the release
adapter files. Both profiles used the stock OpenClaw harness with the native
memory slot set to `none`, native memory search off and Moon learning and
embedding off. Moon used lexical retrieval. Each cell below has 40 measured
turns after one excluded warmup.

| Context engine and question | Calls per turn, in order | First text p50 / p95 | Final receipt p50 / p95 | Scripted outcome |
| --------------------------- | ------------------------ | -------------------: | ----------------------: | ---------------- |
| Built-in, ordinary          | Answer                   |          98 / 125 ms |            118 / 150 ms | 40 correct       |
| Built-in, saved decision    | Answer                   |          98 / 110 ms |            118 / 144 ms | 40 abstentions   |
| Moon 2.9.5, ordinary        | Plan, answer             |         118 / 150 ms |            145 / 180 ms | 40 correct       |
| Moon 2.9.5, saved decision  | Plan, select, answer     |         158 / 194 ms |            186 / 231 ms | 40 cited matches |

The control for a saved decision had no access to the vault. Its abstention is
the expected negative control. On ordinary questions the engine performed a
planning call even when it skipped recall. The built-in ordinary first-text p95
was 140 ms in a previous run and reached 236 ms under heavier load. Compare each
candidate with a control measured in the same run. Each report includes the
individual timing pairs.

## Corpus and access

Both probes seed fresh SQLite files using the released Moon CLI with an explicit
home and database. The corpus includes an active publication, a private fact
with admitted speaker evidence and a withdrawn publication. The preflight checks
a positive match for the private owner, exclusion from public and widened
audiences, and presence before and absence after withdrawal.

The developer tool registers through the V2 ordinary plugin tool interface. It
invokes `recall-candidates` with an empty reader set, which selects explicit
publications. A host session selector alone cannot establish the actual readers
of a private message. Store-level owner queries in the corpus preflight are
trusted fixture inputs, separate from proof about a chat route.
[OpenClaw tool contract](https://docs.openclaw.ai/plugins/tool-plugins)

### Route decisions for the on-demand prototype

| Route                                               | Public lookup                                                | Private lookup            | Automatic user capture                                           | Delivered reply history                      |
| --------------------------------------------------- | ------------------------------------------------------------ | ------------------------- | ---------------------------------------------------------------- | -------------------------------------------- |
| Loopback Gateway `/tools/invoke`                    | Verified against real SQLite                                 | Withheld                  | No admitted chat turn                                            | Inapplicable                                 |
| Gateway `/v1/chat/completions` on the stock harness | Verified model-issued tool call and returned result          | Withheld                  | Original readers unproven                                        | HTTP stream receipt only                     |
| Discord DM                                          | Public records only if the tool is available on that route   | Unqualified in vault mode | Original, recoverable admission unproven                         | Missing durable recipient and delivery proof |
| Discord guild room                                  | Same public policy, transport untested                       | Withheld                  | Current membership cannot recover the original reader set        | A missing delivery mirror is ambiguous       |
| TUI, Control UI and native Codex                    | Public policy only, tool invocation untested on these routes | Withheld                  | An authenticated profile alone cannot establish capture coverage | Final readers unverified                     |

Both Gateway routes returned the correct published record and zero matches for
the private and withdrawn facts. The host supplied no `memoryAudience` on any of
the six invocations per profile. This held with the native memory slot set to
`none` and with `memory-core` selected for keyword-only search. The model
catalogue omitted native `memory_search` in both profiles. Independent lookup
through the native memory provider still needs qualification.

After these lookups the probe disconnected its Moon executable. With the vault
tool still advertised, the stock harness answered an ordinary question in one
model request in both profiles. Five offline guard tests cover missing and
revoked host authority and rejection of a result outside the public collection.
Existing verified-DM support in the released Moon context engine has its own
admission and delivery path. [Released audience rules](memory-privacy.md)

## Restart and delivery

The recovery probe uses the active package's SDK and real host SQLite storage
with a synthetic channel transport. It saves a cursor, appends fixture turns
while the consumer is absent, terminates the writer and resumes from the saved
cursor in a fresh process. It also reads the persisted database independently.
Three user entries and three authored replies survived. Duplicate input and
mirror appends retained their IDs. Replaying a page returned the same entries.
Advancing the cursor yielded an empty next page.

One successful fixture delivery had a durable `channel-final` mirror. A failed
send and a successful send for which the mirror was omitted both left authored
replies without settlement evidence. An inbound source ID on such a mirror is
insufficient to identify the outbound platform message. A transcript append also
lacks the selected engine's accepted-turn guarantee. The probe changed the room
membership during downtime. Moon's reader check saw the new member but the
transcript could not supply the original reader set.
[Host transcript cursor and delivery mirrors](https://docs.openclaw.ai/plugins/sdk-runtime/agent#channel-delivery-mirrors)

**Decision for the vault.** Proceed with ordinary public lookup. Keep private
reads and automatic capture off on an unverified route. Recovery needs both
durable host evidence and the original admission and audience. Private reply
history also needs confirmed delivery and its readers. Preserve an observable
coverage gap when any of these facts are missing.

## Reproduce

Run from the repository root with Deno 2, the Node executable for OpenClaw and
the clean Moon 2.9.5 binary. Set `vault_host` to the active OpenClaw package
directory containing `openclaw.mjs` and `dist`. A CLI wrapper can forward to a
different package than the global npm prefix. For this historical comparison,
point `vault_release_adapter` at the 2.9.5 release adapter. The runner checks
its digest. The [public vault guide](public-vault.md) runs the candidate
comparison against the current checkout.

```sh
vault_node="$(node -p 'process.execPath')"
vault_moon="$(realpath "$(command -v moon)")"
vault_host="/absolute/path/to/active/openclaw"
vault_launcher="$vault_host/openclaw.mjs"
vault_release_adapter="/absolute/path/to/moon-2.9.5/assets/openclaw-plugin"

vault_probe() {
  deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
    --allow-run="$vault_node,$vault_moon" --allow-net=127.0.0.1 "$@"
}

vault_probe tools/vault-baseline.ts "$vault_node" "$vault_launcher" "$vault_moon" 40 "$vault_release_adapter"
vault_probe tools/vault-tool-probe.ts "$vault_node" "$vault_launcher" "$vault_moon"
vault_probe tools/vault-tool-probe.ts "$vault_node" "$vault_launcher" "$vault_moon" memory-core
"$vault_node" tools/vault-capture-probe.mjs "$vault_host"
deno test --no-config --no-remote tools/vault-tool-probe.test.ts
```

The commands remove their temporary profiles on completion and emit a JSON
report for each integration probe. The recovery probe deliberately terminates
its own temporary writer. The ordinary tool and fixture model are outside the
shipping plugin.
