import assert from "node:assert/strict";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import moon, { __moonTest } from "./index.js";

async function granted(variable: string) {
  return (await Deno.permissions.query({ name: "env", variable })).state ===
      "granted"
    ? Deno.env.get(variable)
    : undefined;
}
const binary = await granted("MOON_TEST_BINARY"),
  root = await granted("MOON_PROFILE_TEST_ROOT");

Deno.test({
  name:
    "vault-only service resumes a prior week's exact proposal under one-call budgets and a restart cannot duplicate it",
  ignore: !binary || !root,
  fn: async () => {
    assert(root && binary);
    const home = join(root, "weekly-" + crypto.randomUUID()),
      path = join(home, "state", "moon.sqlite");
    const prefix = [
      binary,
      "--home",
      home,
      "--database",
      path,
      "--dimensions",
      "64",
      "--json",
    ];
    type Options = { input?: string };
    const execute = async (argv: string[], opts: Options = {}) => {
      assert.deepEqual(argv.slice(0, prefix.length), prefix);
      const child = new Deno.Command(binary, {
        args: argv.slice(1),
        stdin: "piped",
        stdout: "piped",
        stderr: "piped",
      }).spawn();
      const writer = child.stdin.getWriter();
      if (opts.input) await writer.write(new TextEncoder().encode(opts.input));
      await writer.close();
      const r = await child.output();
      return {
        code: r.code,
        stdout: new TextDecoder().decode(r.stdout),
        stderr: new TextDecoder().decode(r.stderr),
      };
    };
    const cli = async (args: string[], input?: string) => {
      const result = await execute([...prefix, ...args], { input });
      assert.equal(result.code, 0, result.stderr);
      return JSON.parse(result.stdout);
    };
    await cli(["init"]);
    await Deno.writeTextFile(
      join(home, "moon.toml"),
      [
        "[learning.l1]",
        "enabled=false",
        "[learning.l2]",
        "enabled=false",
        'model="fixture/weekly-only"',
        "fallback_enabled=false",
        "[learning.weekly]",
        "enabled=true",
        'at="00:00"',
        'weekday="sunday"',
        'timezone="UTC"',
        "batch_size=8",
        "max_batches=4",
        "max_model_calls=1",
      ].join("\n"),
    );
    const phrases = [
      "Rowan inspected the red lighthouse lamp.",
      "Blair replaced the red lighthouse lamp.",
    ];
    for (const phrase of phrases) {
      await cli([
        "privacy",
        "publish",
        "--actor",
        "discord:10000000000000001",
        "--kind",
        "fact",
      ], phrase);
    }
    const db = new DatabaseSync(path);
    try {
      // The seed editions represent records available before last week's cutoff.
      db.prepare("UPDATE weekly_seen SET available_ms=1").run();
      const now = Date.now();
      const config = await cli(["config", "show"]);
      const calls: string[] = [], problems: string[] = [];
      let proposal: unknown;
      type Model = {
        prompt: string;
        model: string;
        sessionId: string;
        toolsAllow: string[];
        sessionPersistence: string;
        disableTools: boolean;
      };
      type Service = { start(): void; stop(): Promise<void> };
      let service: Service | undefined;
      let observe: ((argv: string[], status: string) => void) | undefined;
      const api = {
        config: { plugins: { slots: { contextEngine: "legacy" } } },
        pluginConfig: {
          moonPath: binary,
          moonHome: home,
          dimensions: 64,
          learningEnabled: true,
          embeddingEnabled: false,
        },
        logger: { error: (m: string) => problems.push(m) },
        on() {
          throw new Error("unexpected conversation hook in vault mode");
        },
        registerContextEngine() {},
        registerCompactionProvider() {},
        registerService(s: Service) {
          service = s;
        },
        runtime: {
          system: {
            async runCommandWithTimeout(argv: string[], options: Options) {
              const result = await execute(argv, options);
              if (result.code === 0) {
                observe?.(argv, JSON.parse(result.stdout).status);
              }
              return result;
            },
          },
          agent: {
            runEmbeddedAgent(call: Model) {
              calls.push(call.sessionId);
              assert.equal(call.model, "weekly-only");
              assert(call.disableTools);
              assert.deepEqual(call.toolsAllow, []);
              assert.equal(call.sessionPersistence, "detached");
              const evidence = JSON.parse(
                call.prompt.split("Weekly evidence (JSON):\n")[1],
              );
              const records = evidence.records as {
                doc_id: number;
                originals: { quote: string }[];
              }[];
              assert.deepEqual(
                records.flatMap((r) => r.originals.map((o) => o.quote)).sort(),
                [...phrases].sort(),
              );
              let verdict: unknown;
              if (evidence.proposal) {
                assert.deepEqual(evidence.proposal, proposal);
                assert.match(evidence.proposal_hash, /^[0-9a-f]{64}$/);
                verdict = { decision: "accept" };
              } else {
                assert.equal(calls.length, 1);
                proposal = {
                  changes: [{
                    op: "create",
                    name: "Lighthouse maintenance",
                    members: records.map((r) => r.doc_id),
                  }],
                  reason: "clearer_navigation",
                };
                verdict = proposal;
              }
              return { payloads: [{ text: JSON.stringify(verdict) }] };
            },
          },
        },
      };
      await __moonTest.runWeeklyReview(
        api,
        __moonTest.resolveSettings(api),
        config,
        now - 7 * 86400000,
      );
      const saved = db.prepare("SELECT state,changed_count FROM weekly_batches")
        .get()!;
      assert.equal(saved.state, "review");
      assert.equal(saved.changed_count, 0);
      assert.equal(calls.length, 1);
      for (const status of ["applied", "budget"]) {
        const done = Promise.withResolvers<void>();
        observe = (argv, result) => {
          if (
            (argv.includes("weekly-prepare") ||
              argv.includes("weekly-review")) && result === status
          ) done.resolve();
        };
        moon.register(api);
        assert(service);
        const worker = service;
        const timeout = setTimeout(
          () =>
            done.reject(
              new Error("weekly service timed out: " + problems.join(", ")),
            ),
          15_000,
        );
        try {
          worker.start();
          await done.promise;
        } finally {
          clearTimeout(timeout);
          await worker.stop();
        }
        assert.deepEqual(problems, []);
      }
      assert.equal(new Set(calls).size, 2);
      assert.equal(calls.length, 2);
      const allocations = db.prepare(
        "SELECT occurrence,count(*) AS n FROM weekly_attempts GROUP BY occurrence ORDER BY occurrence",
      ).all();
      assert.deepEqual(allocations.map((a) => a.n), [1, 1]);
      assert.equal(
        Date.parse(String(allocations[1].occurrence)) -
          Date.parse(String(allocations[0].occurrence)),
        7 * 86400000,
      );
      assert.equal(
        db.prepare("SELECT count(*) AS n FROM weekly_category_revisions").get()!
          .n,
        1,
      );
      assert.equal(
        db.prepare("SELECT state FROM weekly_batches").get()!.state,
        "applied",
      );
    } finally {
      db.close();
    }
  },
});
