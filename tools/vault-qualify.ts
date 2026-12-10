// Compare all ordinary-turn repetitions from one candidate and environment.
import { createHash } from "node:crypto";
import {
  ordinaryBudget,
  ordinaryLimits,
  type Pair,
  quantile,
} from "./vault-baseline.ts";

const timingFields = [
  "providerArrivalMs",
  "providerReadyMs",
  "firstMs",
  "finalMs",
] as const;

function object(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("Invalid report object");
  }
  return value as Record<string, unknown>;
}

function timing(value: unknown): Pair["vault"] {
  const row = object(value);
  let previous = 0;
  for (const key of timingFields) {
    const ms = row[key];
    if (typeof ms !== "number" || !Number.isFinite(ms) || ms < previous) {
      throw new Error("Invalid or unordered phase timings");
    }
    previous = ms;
  }
  return row as Pair["vault"];
}

function readReport(value: unknown) {
  const report = object(value);
  const order = report.launchOrder;
  if (
    report.comparison !== "ordinary paired" ||
    report.moonProcessLaunches !== 0 ||
    report.warmupPerCell !== 1 || report.nativeMemorySearch !== false ||
    report.learning !== false ||
    typeof report.dirty !== "boolean" ||
    !Array.isArray(order) || order.length !== 2 ||
    !(order[0] === "disabled" && order[1] === "vault" ||
      order[0] === "vault" && order[1] === "disabled")
  ) {
    throw new Error(
      "Expected two ordinary profiles, one warmup and zero Moon launches",
    );
  }
  const tags: Record<string, string | boolean> = { dirty: report.dirty };
  for (
    const key of [
      "host",
      "release",
      "commit",
      "adapterDigest",
      "provider",
      "session",
      "delivery",
      "harness",
      "toolProfile",
      "memorySlot",
      "mode",
    ]
  ) {
    const tag = report[key];
    if (typeof tag !== "string" || !tag.trim()) {
      throw new Error("Missing comparison metadata: " + key);
    }
    tags[key] = tag;
  }
  if (
    !/^[a-f0-9]{40}$/.test(String(tags.commit)) ||
    !/^[a-f0-9]{64}$/.test(String(tags.adapterDigest))
  ) {
    throw new Error("Invalid binary commit or adapter digest");
  }
  const declared = object(report.ordinaryBudget);
  if (
    declared.p50LimitMs !== ordinaryLimits.p50LimitMs ||
    declared.p95LimitMs !== ordinaryLimits.p95LimitMs
  ) {
    throw new Error("Incomparable ordinary-turn budget limits");
  }
  if (
    !Array.isArray(report.pairs) || !report.pairs.length ||
    report.pairs.length > 500 ||
    report.pairs.length !== report.rounds
  ) throw new Error("Missing or inconsistent raw pair count");
  const pairs = report.pairs.map((value, i): Pair => {
    const pair = object(value);
    const firstArm = pair.firstArm;
    if (
      (firstArm !== "disabled" && firstArm !== "vault") ||
      firstArm !== order[i % 2]
    ) {
      throw new Error("Pair order disagrees with alternating launch order");
    }
    return {
      firstArm,
      disabled: timing(pair.disabled),
      vault: timing(pair.vault),
    };
  });
  if (!Array.isArray(report.summary) || report.summary.length !== 2) {
    throw new Error("Missing ordinary profile summaries");
  }
  for (const arm of ["disabled", "vault"]) {
    const s = report.summary.find((v) => object(v).arm === arm);
    if (
      !s || s.question !== "ordinary" || s.correct !== pairs.length ||
      s.abstained !== 0 ||
      JSON.stringify(s.modelCallsPerTurn) !== '["answer"]'
    ) {
      throw new Error("Expected one correct answer call per ordinary turn");
    }
  }
  // Use the measured vectors as identity so copied files, changed aggregate
  // fields and reordered copies cannot qualify as separate repetitions.
  const measurements = pairs.map((p) =>
    JSON.stringify(timingFields.flatMap((k) => [p.disabled[k], p.vault[k]]))
  ).sort();
  const fingerprint = createHash("sha256").update(JSON.stringify(measurements))
    .digest("hex");
  function control(key: "firstMs" | "finalMs") {
    const values = pairs.map((p) => p.disabled[key]);
    return { p50: quantile(values, .5), p95: quantile(values, .95) };
  }
  return {
    tags,
    fingerprint,
    firstArm: pairs[0].firstArm,
    pairCount: pairs.length,
    control: { first: control("firstMs"), final: control("finalMs") },
    budget: ordinaryBudget(pairs),
  };
}

export function qualifyOrdinary(inputs: { file: string; data: unknown }[]) {
  const runs: {
    file: string;
    result?: ReturnType<typeof readReport>;
    error?: string;
  }[] = [];
  const issues: string[] = [];
  const seen = new Set<string>();
  let profile: string | undefined;
  for (const { file, data } of inputs) {
    try {
      const result = readReport(data);
      runs.push({ file, result });
      const key = JSON.stringify(result.tags);
      profile ??= key;
      if (profile !== key) {
        issues.push("Incomparable build or fixture: " + file);
      }
      if (seen.has(result.fingerprint)) {
        issues.push("Repeated measurement: " + file);
      }
      seen.add(result.fingerprint);
      if (result.pairCount < ordinaryLimits.minPairs) {
        issues.push("Insufficient measured pairs: " + file);
      }
    } catch (e) {
      runs.push({
        file,
        error: e instanceof Error ? e.message : "Invalid report",
      });
      issues.push("Unreadable or invalid report: " + file);
    }
  }
  const valid = runs.flatMap((r) => r.result ? [r.result] : []);
  if (new Set(valid.map((r) => r.firstArm)).size !== 2) {
    issues.push("Both independent launch orders are required");
  }
  function spread(endpoint: "first" | "final", percentile: "p50" | "p95") {
    const values = valid.map((r) => r.control[endpoint][percentile]);
    return Math.max(...values) - Math.min(...values);
  }
  const controls = valid.length < 2
    ? []
    : (["first", "final"] as const).map((endpoint) => {
      const p50SpreadMs = spread(endpoint, "p50"),
        p95SpreadMs = spread(endpoint, "p95");
      return {
        endpoint,
        p50SpreadMs,
        p95SpreadMs,
        stable: p50SpreadMs <= ordinaryLimits.p50LimitMs &&
          p95SpreadMs <= ordinaryLimits.p95LimitMs,
      };
    });
  const status = issues.length
    ? "inadequate"
    : controls.some((c) => !c.stable)
    ? "unstable"
    : valid.some((r) => r.budget.status === "miss")
    ? "miss"
    : "pass";
  return { status, limits: ordinaryLimits, issues, controls, runs };
}

if (import.meta.main) {
  const inputs = [];
  for (const file of Deno.args) {
    let data: unknown;
    try {
      data = JSON.parse(await Deno.readTextFile(file));
    } catch { /* A bad input must not hide other runs. */ }
    inputs.push({ file, data });
  }
  const result = qualifyOrdinary(inputs);
  console.log(JSON.stringify(result, null, 2));
  Deno.exitCode = result.status === "pass" ? 0 : 1;
}
