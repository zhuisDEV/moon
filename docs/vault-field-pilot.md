# Vault field evaluation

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
