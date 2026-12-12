# Vault field evaluation

For the separate 150-case model and storage check, see
[Judgement evaluation](vault-judgement.md). The
[shared history and Astra trial](vault-history.md) separates 144 synthetic
conversation turns from six authorised native model requests. Neither requires
installing the candidate.

## Bilingual graph pilot

This rehearsal uses two private personal WebChat inputs in a temporary vault.
The first identifies a survey's calibration marker in English. The second gives
the marker's annual inspection month in Chinese. A stock Gateway authenticates
the synthetic user and acknowledges both turns through a loopback fixture. Moon
is the selected engine with `automaticRecall: false`. The probe checks the two
active host events, sender, exclusive ownership, exact evidence and pending job
identities. It then closes that Gateway and opens a second isolated one with the
built-in engine. Moon's worker must recover the same queue, learn both facts and
nominate the pair. The probe enables the automatic preset's independent link
review policy on a loopback-only route. After L1 proposes a connection, it waits
for the next real minute boundary and starts a fresh reviewer Gateway. It never
alters queue timestamps. A pending connection must remain invisible to retrieval
until approval.

Run from the repository root with a matching local build and absolute paths. The
default model replies are scripted. No live profile, account or embedding
provider is required.

```sh
cargo build --locked --release --bin moon
pilot_node="$(node -p 'process.execPath')"
pilot_launcher=/absolute/path/to/openclaw/openclaw.mjs
pilot_moon="$PWD/target/release/moon"
graph_trial() {
  deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
    --allow-run="$pilot_node,$pilot_moon${1:+,$1}" --allow-net=127.0.0.1 \
    tools/vault-graph-pilot.ts "$pilot_node" "$pilot_launcher" "$pilot_moon" "$@"
}
graph_trial
cargo test --locked --test graph_quality
```

The direct lookup runs after extraction and before the link judgement. The
second lookup uses the same audience and query after the worker stops. The
reverse lookup starts with the unsegmented Chinese phrase `复检`. The eight
disclosure checks cover both queries as public, another user, a mixed audience
and public vault search. The Rust cases also replace a previous rule, reject
misleading pairs and check temporal permissions in both languages.

### On-device inference

To test model judgement, pass an absolute path to a trusted offline executable
that reads one UTF-8 prompt from stdin and prints just its answer. The driver
runs with an empty inherited environment and a temporary working directory. The
Deno network restriction applies to the harness. Only choose a driver whose own
execution stays local. An example for a Mac with the macOS 27 SDK and an
available Apple on-device system model follows.

```sh
pilot_dir="$(mktemp -d)"
cat >"$pilot_dir/local.swift" <<'SWIFT'
import Foundation
import FoundationModels

@main struct OnDevice {
    static func main() async {
        guard case .available = SystemLanguageModel.default.availability,
              let input = String(data: FileHandle.standardInput.readDataToEndOfFile(), encoding: .utf8),
              !input.isEmpty else { exit(2) }
        do {
            let session = LanguageModelSession(model: SystemLanguageModel.default)
            let options = GenerationOptions(samplingMode: .greedy, maximumResponseTokens: 650)
            let response = try await session.respond(to: input, options: options)
            print(response.content)
        } catch {
            exit(3)
        }
    }
}
SWIFT
swiftc -parse-as-library "$pilot_dir/local.swift" -o "$pilot_dir/on-device"
graph_trial "$pilot_dir/on-device"
```

The optional driver receives Moon's curator, proposer and reviewer prompts
without host boilerplate. The harness strips a single outer Markdown fence and
makes no changes to the JSON fields. Moon validates the results and writes
accepted work. The positive path uses two extra driver calls to answer the same
question from each packet. It must abstain before the link and give the correct
month afterwards. These answer calls measure grounding separately from
OpenClaw's chat UI and planner.

Two independent controls use the same production prompt builders and validators.
One compares a novel with a similarly named physical marker. A false proposal
must be rejected by a fresh reviewer. The other corrects July to September in
Chinese and must keep the exact target and key. They have no write access. A
model miss yields a non-zero exit and an aggregate report with stage timings and
scores. The report never includes raw model responses, private profile IDs or
text. The driver can be invoked at most nine times. The two foreground
acknowledgements remain scripted in both modes.
[Results and limitations](vault-qualification.md#bilingual-graph-results)

## Three-question rehearsal

The pilot opens a temporary vault and stock Gateway with the built-in context
engine. It seeds a randomly named calibration marker, withdraws it and publishes
its replacement. Direct OpenClaw `moon_search` and `moon_read` calls establish
the expected result independently of the answering model. The ordinary command
stops here with zero model turns.

Use the candidate binary, the active OpenClaw launcher, and the matching
installed Codex plugin and native executable. Use absolute paths.

```sh
vault_node="$(node -p 'process.execPath')"
vault_launcher=/absolute/path/to/openclaw/openclaw.mjs
vault_moon="$PWD/target/release/moon"
codex_plugin=/absolute/path/to/node_modules/@openclaw/codex
codex_bin=/absolute/path/to/the/native/codex/binary
run_pilot() {
  deno run --no-config --no-remote --no-prompt --allow-read --allow-write \
    --allow-run="$vault_node,$vault_moon,$codex_bin" --allow-net=127.0.0.1 \
    tools/vault-field-pilot.ts "$@" "$vault_node" "$vault_launcher" "$vault_moon" "$codex_plugin" "$codex_bin"
}
run_pilot
```

For an included-allowance-only pilot, run the following command. It checks the
existing sign-in and runs the synthetic direct-tool checks. The current native
route can draw on account credits after included usage runs out. It offers no
per-turn spending restriction, so this mode reports `included_only_unavailable`
with zero chat turns.

```sh
run_pilot --included-only "$pilot_native_codex_home"
```

For a separately authorised credit-enabled run, supply a native Codex home
signed in with ChatGPT. The temporary Gateway uses this account directly.
OpenClaw and Moon state, synthetic workspaces and local logs stay in the
temporary directory. The native Codex process has access to the selected account
home and may record synthetic sessions there. The profile disables session
discovery, supervision, native memories, learning, channels and fallback models.
Model requests use the account's allowance and can consume paid credits. The
receipt names the requested model.

```sh
run_pilot --allow-account-credits "$pilot_native_codex_home" > "$private_report_dir/vault-pilot.json"
```

The real run dispatches up to three fresh conversations with no supervisor
retries. A chat can use multiple provider calls to execute tools. The user
questions contain neither the answer nor any instruction to search Moon.

- The corrected question must trigger a search, open the current reference,
  answer with the new identifier and cite it. A mention of the withdrawn
  identifier fails. This exercises replacement of an explicit publication.
  Private write and correction tests use the [personal route](vault-writes.md).
- The absent decision must trigger a lookup and receive the requested `Unknown`
  answer.
- The arithmetic question must receive the right answer with zero Moon calls.

The observer records successful Moon command executions, matched evidence and
citation flags. The JSON omits prompts, answers, searched phrases and account
identifiers. `miss` records a completed trio with a failed check. `incomplete`
records an interrupted dispatch. Count every attempted chat including
interrupted runs when reviewing inference usage.

On 10 December 2026, the isolated OpenClaw 2026.12.7 Gateway passed the direct
search and exact-read checks with the built-in engine. The included-only
preflight returned `included_only_unavailable` and dispatched zero chat turns.
Spontaneous lookup and answer quality remain open for field evaluation.

## Everyday use

Over 3–7 days, sample at least 50 varied real requests. Include ordinary turns
where Moon received zero calls. Extend the sample if fewer than 20 had a known
relevant memory. Keep content and evidence in the operator's private workspace.
For each selected request, record the human judgement, whether an eligible
original existed at that time, whether the agent searched and opened it, whether
the final answer used the current evidence, and any stale or unsupported claim.
Separate a correct abstention from a missed lookup. Report counts with their
denominators and inspect time to first visible text and final reply by task
type.

In vault-only mode, the host transcript or tool trace supplies the lookup and
answer evidence. The context engine's injection metrics do not count ordinary
vault-only turns. Compare real misses and unnecessary lookups before deciding
whether to improve the optional engine.
[Quality and privacy protocol](memory-improvement-plan.md)
