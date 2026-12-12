import assert from "node:assert/strict";
import { ProbeError } from "./probe-codex-route.ts";
import { runNativeTrial, TrialLimit } from "./vault-astra-smoke.ts";

Deno.test("Astra preflight has no reservation and rejects ambiguous opt-ins", async () => {
  await assert.rejects(
    new TrialLimit().reserve(),
    (e) => e instanceof ProbeError && e.code === "preflight_ready",
  );
  for (
    const extra of [
      ["--allow-account-credits"],
      ["--allow-account-credits", "relative"],
      ["--allow-account-credits", "/ledger", "7"],
      ["--allow-account-credits=false", "/ledger"],
    ]
  ) {
    await assert.rejects(
      runNativeTrial([
        "/fixture/moon",
        "/fixture/codex",
        "/fixture/home",
        ...extra,
      ]),
      (e) => e instanceof ProbeError && e.code === "invalid_arguments",
    );
  }
});

Deno.test("Astra caps reservations at six and cannot reuse an existing ledger", async () => {
  const paths = new Set<string>();
  const write: typeof Deno.writeTextFile = (path, text, options) => {
    assert.deepEqual(options, { mode: 0o600, createNew: true });
    assert.equal(text, "reserved\n");
    if (paths.has(String(path))) throw new Deno.errors.AlreadyExists();
    paths.add(String(path));
    return Promise.resolve();
  };
  const limit = new TrialLimit("/ledger", write);
  await Promise.all(Array.from({ length: 6 }, () => limit.reserve()));
  await assert.rejects(
    limit.reserve(),
    (e) => e instanceof ProbeError && e.code === "trial_limit",
  );
  await assert.rejects(
    new TrialLimit("/ledger", write).reserve(),
    Deno.errors.AlreadyExists,
  );
  assert.deepEqual(
    [...paths],
    Array.from({ length: 6 }, (_, i) => "/ledger/attempt-" + (i + 1)),
  );
});
