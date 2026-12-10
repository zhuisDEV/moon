import { strict as assert } from "node:assert";
import { qualifyOrdinary } from "./vault-qualify.ts";

function report(reverse: boolean, controlMs: number, tail = 0, count = 40) {
  const launchOrder = reverse ? ["vault", "disabled"] : ["disabled", "vault"];
  const timing = (ms: number) => ({
    providerArrivalMs: 1,
    providerReadyMs: 2,
    firstMs: ms,
    finalMs: ms + 3,
  });
  const data = {
    host: "fixture",
    comparison: "ordinary paired",
    launchOrder,
    moonProcessLaunches: 0,
    commit: "a".repeat(40),
    adapterDigest: "b".repeat(64),
    release: "2.9.5",
    dirty: true,
    provider: "loopback",
    harness: "openclaw",
    toolProfile: "messaging",
    mode: "lexical",
    session: "fresh",
    delivery: "SSE",
    memorySlot: "none",
    learning: false,
    nativeMemorySearch: false,
    warmupPerCell: 1,
    rounds: count,
    // Spoofed aggregates must have no influence on qualification.
    ordinaryBudget: { status: "pass", p50LimitMs: 50, p95LimitMs: 100 },
    pairs: Array.from({ length: count }, (_, i) => ({
      firstArm: launchOrder[i % 2],
      disabled: timing(controlMs + i / 100),
      vault: timing(controlMs + i / 100 + (i < 4 ? tail : 0)),
    })),
    summary: launchOrder.map((arm) => ({
      arm,
      question: "ordinary",
      correct: count,
      abstained: 0,
      modelCallsPerTurn: ["answer"],
    })),
  };
  return { file: reverse ? "rev" : "fwd", data };
}

Deno.test("qualification recalculates thresholds and retains misses alongside passes", () => {
  const fwd = report(false, 80), rev = report(true, 85);
  assert.equal(qualifyOrdinary([fwd, rev]).status, "pass");
  const result = qualifyOrdinary([fwd, rev, report(false, 82, 210)]);
  assert.equal(result.status, "miss");
  assert.deepEqual(result.runs.map((r) => r.result?.budget.status), [
    "pass",
    "pass",
    "miss",
  ]);
});

Deno.test("qualification compares full-precision disabled control spreads independently at both endpoints", () => {
  const fwd = report(false, 80), rev = report(true, 130);
  assert.equal(qualifyOrdinary([fwd, rev]).status, "pass");
  for (const p of rev.data.pairs.slice(-4)) {
    p.disabled.finalMs += 50.01;
    p.vault.finalMs += 50.01;
  }
  const result = qualifyOrdinary([fwd, rev]);
  assert.equal(result.status, "unstable");
  assert.equal(result.controls[0].stable, true);
  assert.equal(result.controls[1].stable, false);
  assert(Math.abs(result.controls[1].p95SpreadMs - 100.01) < .000001);
});

Deno.test("independent ordinary runs require valid comparable raw measurements and both orders", () => {
  const fwd = report(false, 80);
  assert.equal(qualifyOrdinary([fwd]).status, "inadequate");
  assert.equal(qualifyOrdinary([fwd, report(false, 83)]).status, "inadequate");
  // A renamed copy with the orders reversed is still the same measured data.
  assert.equal(qualifyOrdinary([fwd, report(true, 80)]).status, "inadequate");
  assert.equal(
    qualifyOrdinary([fwd, report(true, 82, 0, 39)]).status,
    "inadequate",
  );
  const differentBuild = report(true, 83);
  differentBuild.data.adapterDigest = "f".repeat(64);
  assert.equal(qualifyOrdinary([fwd, differentBuild]).status, "inadequate");
  const differentLimits = report(true, 83);
  differentLimits.data.ordinaryBudget.p95LimitMs = 101;
  assert.equal(qualifyOrdinary([fwd, differentLimits]).status, "inadequate");
  const malformed = report(true, 84);
  malformed.data.pairs[1].vault.providerReadyMs = 1000;
  const result = qualifyOrdinary([fwd, malformed, {
    file: "bad-json",
    data: null,
  }]);
  assert.equal(result.status, "inadequate");
  assert.equal(result.runs.length, 3);
  assert(result.runs[1].error);
});
