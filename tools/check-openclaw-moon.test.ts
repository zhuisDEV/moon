import {
  modelRuntimeHealthy,
  scheduledState,
  stageDiagnostics,
} from "./check-openclaw-moon.js";

Deno.test("stage diagnostics identify the native Codex output limit for each learning stage", () => {
  for (
    const [primaryReasoning, fallbackReasoning, maxOutputTokens] of [
      ["medium", "low", 8192],
      ["max", "max", 32768],
    ] as const
  ) {
    const settings = {
      primaryModel: "openai/primary",
      primaryReasoning,
      fallbackModel: "openai/fallback",
      fallbackReasoning,
      maxOutputTokens,
    };
    const report = stageDiagnostics(settings);
    if (
      report.max_output_tokens !== maxOutputTokens ||
      report.native_codex_output_limit !== "not_enforced" ||
      report.requested_effort !== primaryReasoning ||
      report.fallback_requested_effort !== fallbackReasoning
    ) throw new Error("incorrect stage diagnostics");
    if (
      stageDiagnostics({ ...settings, fallbackModel: null })
        .fallback_requested_effort !== null
    ) throw new Error("unexpected effort for disabled fallback");
  }
});

Deno.test("model runtime health handles optional startup status on a ready gateway", () => {
  const ready = { ok: true, coreReady: true };
  const cases = [
    [ready, true],
    [{ ok: true, coreReady: false }, false],
    [{ ok: false, coreReady: true }, false],
    [{ ok: true }, false],
    [{ coreReady: true }, false],
    [{}, false],
    [{ ...ready, modelRuntime: { degraded: false } }, true],
    [{ ...ready, modelRuntime: { degraded: true } }, false],
    [{ ...ready, modelRuntime: { degraded: "false" } }, false],
    [{ ...ready, modelRuntime: {} }, false],
    [{ ...ready, modelRuntime: null }, false],
  ] as const;
  for (const [gateway, expected] of cases) {
    if (modelRuntimeHealthy(gateway) !== expected) {
      throw new Error(
        `unexpected model runtime health for ${JSON.stringify(gateway)}`,
      );
    }
  }
});

Deno.test("routine learning distinguishes no eligible work, queued evidence and stopped retries", () => {
  const cases = [
    [[], false, "empty_no_receipt"],
    [[], true, "eligible_pending"],
    [[{ batch: 0, failed: 1 }], false, "empty_no_receipt"],
    [[{ batch: 0, failed: 2 }], true, "retry_pending"],
    [[{ batch: 0, failed: 3 }], false, "exhausted"],
    [[{ batch: 0, failed: 2, expired: 1 }], true, "exhausted"],
    [[{ batch: 0, failed: 2, leased: 1 }], true, "in_progress"],
    [[{ batch: 0, failed: 2, committed: 1 }], false, "committed"],
    [[{ batch: 0, committed: 1 }, { batch: 1, failed: 3 }], true, "exhausted"],
    [
      [{ batch: 0, committed: 1 }, { batch: 1, committed: 1 }],
      true,
      "daily_limit_reached",
    ],
  ] as const;
  for (const [batches, eligible, expected] of cases) {
    const actual = scheduledState(batches, 2, eligible);
    if (actual !== expected) {
      throw new Error(`expected ${expected}, got ${actual}`);
    }
  }
});
