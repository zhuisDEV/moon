import { strict as assert } from "node:assert";
import { ordinaryBudget } from "./vault-baseline.ts";

function pair(disabled: number, vault: number) {
  const timing = (ms: number) => ({
    providerArrivalMs: ms / 2,
    providerReadyMs: ms / 2,
    firstMs: ms,
    finalMs: ms + 10,
  });
  return {
    firstArm: "disabled" as const,
    disabled: timing(disabled),
    vault: timing(vault),
  };
}

Deno.test("ordinary budget compares endpoint percentiles independently of paired tail variation", () => {
  // Both profiles have identical latencies, but the slow rounds differ.
  const rows = Array.from(
    { length: 40 },
    (_, i) => pair(i < 4 ? 800 : 100, i >= 4 && i < 8 ? 800 : 100),
  );
  const report = ordinaryBudget(rows);
  assert.equal(report.status, "pass");
  assert.equal(report.final.p95OverheadMs, 0);
  assert.equal(report.final.pairedDifferenceMs.p95Ms, 700);
});

Deno.test("ordinary budget applies both limits at full precision and requires forty pairs", () => {
  const rows = Array.from(
    { length: 40 },
    (_, i) => pair(100, i < 36 ? 150 : 200),
  );
  assert.equal(ordinaryBudget(rows.slice(1)).status, "insufficient-samples");
  assert.equal(ordinaryBudget(rows).status, "pass");
  for (const row of rows.slice(-4)) row.vault.finalMs += 0.01;
  const report = ordinaryBudget(rows);
  assert.equal(report.status, "miss");
  assert.equal(report.first.withinLimits, true);
  assert.equal(report.final.withinLimits, false);
  const medianMiss = ordinaryBudget(
    Array.from({ length: 40 }, () => pair(100, 151)),
  );
  assert.equal(medianMiss.first.p50OverheadMs, 51);
  assert.equal(medianMiss.status, "miss");
});
