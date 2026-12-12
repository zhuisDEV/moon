# Public vault tools

The development build exposes four ordinary OpenClaw tools backed by Moon's
SQLite vault. Pair the binary and plugin from the same checkout. The signed
2.9.5 release predates these tools.

| Tool          | Input                                                 | Result                                                                                                                                                     |
| ------------- | ----------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `moon_search` | `{"query":"lighthouse calibration"}`                  | Up to five lexical matches in `records`. Each has a `kind` (`fact` or `skill`), an `excerpt` and a `reference`.                                            |
| `moon_read`   | `{"reference":"<reference returned by moon_search>"}` | The full wording of that exact publication in `record.text`, with its kind and reference. An unavailable revision returns `{"record":null}`.               |
| `moon_links`  | `{"reference":"<public reference>"}`                  | Up to 16 reviewed connections, with direction, basis, disposition and two cited public originals. A missing or withdrawn reference returns `{"links":[]}`. |
| `moon_browse` | `{"query":"station handover"}`                        | Up to five categories with eligible public members. Use the returned `next_after` as `after` to read another page.                                         |

A match may also contain up to two reviewed public `links`. The links use the
same fields as [explicit traversal](vault-links.md), including direction,
inference or uncertainty and both exact citations. The bounded sample favours
unresolved differences. It leaves lexical ranking unchanged. Use `moon_links`
for a wider view and keep any disagreement visible in the answer.

Use search when an answer depends on a saved public decision, procedure or fact.
Open the matching record before quoting it or relying on a condition that might
fall outside the excerpt. Cite the returned reference. If search returns an
empty list, an agent can say it found no matching publication. For a
self-contained question, answer directly.

The search query accepts up to 512 Unicode characters. Include at least one
searchable term of two or more characters. Excerpts contain up to 320
characters. The exact read returns the complete publication, up to 8,192 UTF-8
bytes. Category lookup accepts a name or opaque category reference up to 128
characters and returns member excerpts up to 160 UTF-8 bytes.
[Weekly review](vault-weekly.md)

Search prefers a full indexed match for subject terms, then ranks partial
matches by the number of distinct terms they cover. It ignores English question
words when the query contains subject terms. A single Chinese phrase also
matches inside an unspaced sentence. A code such as `RM-728` must match the
original wording, including its separator, even next to Chinese characters. Only
eligible publications enter the ranking. If lexical search finds no match, a
fuzzy comparison considers up to 2,000 eligible publications. Exact reads bypass
search and use the publication identifier directly.

## What a reference can open

Search and read address current, explicitly published wording. A reference has
the form `moon:pub:<publication-nonce>:<revision-digest>`. Its random identifier
is specific to that publication and discloses no sequence of vault writes. Copy
the entire string. Every read checks the current publication and the digest in
SQLite. Withdrawing a publication invalidates its reference for future reads.
Text already delivered to a chat remains part of that conversation.

The existing context engine uses short identifiers inside its recall packets. To
open one of those public facts with `moon_read`, search its wording with
`moon_search` and use the publication reference it returns.

Where the host offers these tools, they expose the same public collection in a
DM and a shared room. Private memories, raw evidence, source documents, topics
and publisher account IDs stay outside the result. OpenClaw checks whether a
tool invocation is still current before and after the database call. A revoked
invocation withholds the result. A vault error is reported separately from an
empty search.

## OpenClaw integration

Enable the candidate plugin in an isolated OpenClaw profile and set its
`moonPath` and `moonHome` to the candidate binary and rehearsal vault. Leave the
context engine at its built-in default (`legacy`) and use the profile's chosen
memory provider. When a tool policy restricts access, permit the relevant public
tools for the intended agent. The tools need no conversation-access or
prompt-injection hook grant. Each lookup starts the Moon binary on demand. The
vault opens existing storage read-only for either lookup. The development
profile can also opt into
[private writes and background learning](vault-writes.md).

A profile that explicitly selects the `moon` context engine can use the same
tools on the same database. That selection additionally enables the existing
engine lifecycle for automatic recall and learning according to the profile's
settings. The public tools keep their public scope under either engine. With
`automaticRecall: false` the Moon engine can keep verified turn intake while
leaving lookup to the answering agent.
[Automatic setup](learning.md#automatic-learning-and-graph-maintenance)

## Reproduce on the stock Gateway

From the repository root, build the candidate and point `vault_launcher` to the
active OpenClaw package's `openclaw.mjs`. These commands start temporary
Gateways with a local scripted model and synthetic publications.

```sh
cargo build --locked
vault_moon="$(realpath target/debug/moon)"
vault_node="$(node -p 'process.execPath')"
vault_launcher="/absolute/path/to/active/openclaw/openclaw.mjs"

vault_probe() {
  deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
    --allow-run="$vault_node,$vault_moon" --allow-net=127.0.0.1 "$@"
}

vault_probe tools/vault-public-tools.ts "$vault_node" "$vault_launcher" "$vault_moon" none
vault_probe tools/vault-public-tools.ts "$vault_node" "$vault_launcher" "$vault_moon" memory-core
vault_probe tools/vault-baseline.ts --candidate "$vault_node" "$vault_launcher" "$vault_moon" 40

vault_reports="$(mktemp -d)"
vault_ordinary() {
  vault_probe tools/vault-baseline.ts --ordinary "$@" "$vault_node" "$vault_launcher" "$vault_moon" 60
}
vault_ordinary           > "$vault_reports/ordinary-1.json"
vault_ordinary --reverse > "$vault_reports/ordinary-2.json"
vault_ordinary           > "$vault_reports/ordinary-3.json"
deno run --no-config --no-remote --allow-read="$vault_reports" tools/vault-qualify.ts \
  "$vault_reports/ordinary-1.json" "$vault_reports/ordinary-2.json" "$vault_reports/ordinary-3.json"
```

The candidate comparison uses OpenClaw's messaging tool profile. It times
ordinary turns with Moon disabled, available as a tool, and selected as the
context engine. It also exercises automatic recall with the optional engine
selected. The [milestone 1 baseline](vault-host-baseline.md) defines the timing
method and its limits.

## Gateway acceptance

On OpenClaw 2026.12.7 (`717efdc`) the stock agent called `moon_search`, opened
the returned reference with `moon_read` and cited the full publication,
including wording beyond its search excerpt. Private, guessed, outdated and
withdrawn references produced the same null result. Disconnecting the Moon
executable still allowed an ordinary question to finish in one model request
with zero Moon process launches.

Both a profile with the native memory slot disabled and one with `memory-core`
passed. In the latter the fixture used `tools.toolSearch=false` to expose the
native search schema directly. The agent then retrieved a synthetic workspace
note through OpenClaw's `memory_search` and a separate publication through Moon.
Each provider returned only its own records. The independent Rust tests also
exercise missing and old databases, Unicode excerpts, expiry and an exact read
following withdrawal. Adding private records with skewed term frequencies
preserved the entire public result list, including its ordering.

### Ordinary-turn timing on 10 December 2026

Each run included 40 ordinary turns per profile, with one excluded warmup and
alternating order. Times below are milliseconds from the streaming client. All
ordinary turns in the disabled and vault profiles used one answering model call.
The optional engine made an additional planning call on ordinary turns and
returned the correct citation on all 40 saved-decision turns in each run.

| Run    | Disabled first text p50 / p95 | Vault first text p50 / p95 | Disabled final p50 / p95 | Vault final p50 / p95 |
| ------ | ----------------------------: | -------------------------: | -----------------------: | --------------------: |
| First  |                     184 / 296 |                  209 / 574 |                220 / 345 |             243 / 679 |
| Repeat |                     144 / 308 |                  161 / 298 |                170 / 334 |             195 / 337 |

Both runs met the 50 ms median overhead budget. In the first run the vault
exceeded the 100 ms p95 budget for both first text and final receipt. The repeat
met both limits.

### Investigation of the 334 ms result

The first run's final-receipt p95 was 679 ms for the vault and 345 ms for the
disabled control. With 40 samples, p95 is the third-slowest turn in each
profile. The vault's 679 ms came from round 22. Its matched control took 591 ms,
an 88 ms difference. The control's 345 ms came from round 25. Two other vault
turns were slower still (937 and 871 ms). The first-text p95 was already 278 ms
higher. The historical runner recorded only first text and final receipt, so the
source of those individual stalls is unknown.

The original workload interleaved an active Moon engine between the ordinary
profiles and gave the disabled control twice as many sessions as the vault,
since it also answered saved-decision questions. To isolate the cost of offering
the tools, the ordinary comparison gives two fresh Gateways the same questions,
warmup and number of fresh sessions. It alternates which profile answers first
and can reverse which Gateway starts first. Both use the messaging tool profile.
The runner checks the tools appeared in the vault's model request, counts Moon
launches and timestamps arrival at the answering fixture, response readiness,
first text and final receipt on the same clock.

Two isolated 60-pair trials with the original adapter digest gave final p95
differences of +17 ms and −20 ms. A separate instrumented run measured 0.34 ms
**in total** inside the original Moon tool factories across 25 ordinary turns
(50 factory calls). The largest individual call took 0.12 ms or less. These
timings cover Moon's synchronous construction of the tools. OpenClaw also
prepares the catalogue and binds a fresh invocation guard for each tool.

Replaying the mixed workload with the original adapter and a Gateway trace
located two slow turns before the model. They finished in 435 and 379 ms. The
answering fixture first received them at 386 and 346 ms and prepared each
response in under 1 ms. The vault Gateway's event loop was active for 323 and
280 ms over those requests, with 40 and 19 ms of garbage collection. Neither
turn launched Moon. A separate CPU-sampled replay showed OpenClaw preparing
tools, committing session changes and dispatching SQLite worker jobs during slow
requests. One of 5,199 Gateway main-thread samples during the 40 measured vault
requests contained a Moon adapter frame. The first run had no corresponding
trace.

The adapter now shares the two immutable parameter schemas across turns and
creates automatic-recall state only when the Moon engine is selected. Each
execution retains its own invocation and audience guards.

### Retest against the ordinary-turn budget

All three preselected 60-pair trials passed on OpenClaw 2026.12.7 (`717efdc`).
The table gives vault minus disabled, in milliseconds, using unrounded endpoint
percentiles before subtraction. Negative values mean that the vault profile
finished sooner at that percentile.

| Workload and launch order | First text, Δp50 | First text, Δp95 | Final receipt, Δp50 | Final receipt, Δp95 |
| ------------------------- | ---------------: | ---------------: | ------------------: | ------------------: |
| Ordinary, disabled first  |             +0.3 |            +22.4 |                +1.1 |               +21.2 |
| Ordinary, vault first     |             −0.9 |            −18.5 |                −1.3 |               −24.1 |
| Ordinary, disabled first  |             +1.8 |             +7.9 |                +2.4 |                +8.9 |
| Original mixed, 40 pairs  |            +16.3 |            +52.7 |               +21.4 |               +40.0 |

The disabled control's p95 spread across the three ordinary runs was 12.4 ms for
first text and 18.4 ms for final receipt, within the 100 ms stability limit. Its
median spread was under 1.3 ms for both endpoints. The vault made zero Moon
process launches and used one answering model call per ordinary turn in all four
runs. The optional engine returned the correct citation on all 40 saved-decision
turns in the mixed run.

Pass all planned ordinary reports to `vault-qualify.ts`. It recalculates the 50
ms p50 and 100 ms p95 budgets from the raw pairs and checks repeat-control
stability and both launch orders. The local result covers warm Gateways, fresh
chat sessions, the scripted loopback model and a debug Moon build. Live provider
inference and Discord delivery require separate measurements.
