import assert from "node:assert/strict";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import moon, { __moonTest } from "./index.js";

async function optional(name: string) {
  return (await Deno.permissions.query({ name: "env", variable: name }))
      .state === "granted"
    ? Deno.env.get(name)
    : undefined;
}
const binary = await optional("MOON_TEST_BINARY"),
  root = await optional("MOON_PROFILE_TEST_ROOT");
Deno.test({
  name:
    "vault service restarts between the nightly proposal and independent review, commits once and preserves both sides of a conflict",
  ignore: !binary || !root,
  fn: async () => {
    assert(binary && root);
    const home = join(root, "links-" + crypto.randomUUID()),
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
    const execute = async (argv: string[], opts: { input?: string }) => {
      assert.equal(argv[0], binary);
      assert(argv.includes(home) && argv.includes(path));
      const child = new Deno.Command(binary, {
        args: argv.slice(1),
        stdin: "piped",
        stdout: "piped",
        stderr: "piped",
      }).spawn();
      const writer = child.stdin.getWriter();
      if (opts.input) await writer.write(new TextEncoder().encode(opts.input));
      await writer.close();
      const out = await child.output();
      return {
        code: out.code,
        stdout: new TextDecoder().decode(out.stdout),
        stderr: new TextDecoder().decode(out.stderr),
      };
    };
    const cli = async (args: string[], input?: string) => {
      const res = await execute([...prefix, ...args], { input });
      assert.equal(res.code, 0, res.stderr);
      return JSON.parse(res.stdout);
    };
    await cli(["init"]);
    await Deno.writeTextFile(
      home + "/moon.toml",
      [
        "[learning.l1]",
        'model = "fixture/fast"',
        "fallback_enabled = false",
        "[learning.l2]",
        "enabled = true",
        'model = "fixture/night"',
        "fallback_enabled = false",
        'daily_at = "02:30"',
        'timezone = "Australia/Sydney"',
      ].join("\n"),
    );
    const records = [
      "Rowan says the observatory has seven mirrors.",
      "Blair says the observatory has eight mirrors.",
    ];
    for (const words of records) {
      await cli([
        "privacy",
        "publish",
        "--actor",
        "discord:10000000000000001",
        "--kind",
        "fact",
      ], words);
    }
    const refs = (await cli(["vault", "search"], "observatory")).records as {
      reference: string;
      excerpt: string;
    }[];
    assert.equal(refs.length, 2);
    const links = async (ref: string) =>
      (await cli(["vault", "links", "--reference", ref])).links;
    const db = new DatabaseSync(path);
    try {
      const models: string[] = [];
      let saved: Record<string, unknown> | undefined;
      // Each iteration boots the production service afresh. The only artificial
      // clock movement is making the newly deferred fixture eligible last night.
      for (const stopAt of ["defer", "propose", "review", "idle"]) {
        let done!: () => void;
        const finished = new Promise<void>((r) => {
          done = r;
        });
        let service!: { start(): void; stop(): Promise<void> };
        const errors: string[] = [];
        const api = {
          pluginConfig: {
            moonPath: binary,
            moonHome: home,
            dimensions: 64,
            learningEnabled: true,
            embeddingEnabled: false,
          },
          config: { plugins: { slots: { contextEngine: "legacy" } } },
          logger: {
            error: (message: string) => {
              errors.push(message);
              done();
            },
          },
          registerContextEngine() {},
          registerCompactionProvider() {},
          registerService(s: typeof service) {
            service = s;
          },
          on() {
            assert.fail("vault service registered an ordinary reply hook");
          },
          runtime: {
            system: {
              async runCommandWithTimeout(
                argv: string[],
                opts: { input?: string },
              ) {
                const res = await execute(argv, opts);
                if (res.code !== 0) return res;
                const result = JSON.parse(res.stdout);
                if (
                  argv.includes("link-propose") &&
                    (stopAt === "defer" || stopAt === "propose") ||
                  argv.includes("link-review") && stopAt === "review" ||
                  argv.includes("link-prepare") && argv.includes("l2") &&
                    stopAt === "idle" && result.status === "idle"
                ) done();
                return res;
              },
            },
            agent: {
              runEmbeddedAgent(
                p: {
                  model: string;
                  prompt: string;
                  sessionPersistence: string;
                  disableTools: boolean;
                  sessionId: string;
                },
              ) {
                models.push(p.sessionId);
                assert.equal(p.sessionPersistence, "detached");
                assert(p.disableTools);
                const evidence = JSON.parse(
                  p.prompt.split("Original evidence (JSON):\n")[1],
                );
                const a = evidence.left.originals[0],
                  b = evidence.right.originals[0];
                assert.deepEqual(new Set([a.quote, b.quote]), new Set(records));
                let decision;
                if (stopAt === "defer") {
                  assert.equal(p.model, "fast");
                  decision = { decision: "defer", reason: "conflicting" };
                } else if (stopAt === "propose") {
                  assert.equal(p.model, "night");
                  assert(!evidence.proposal);
                  saved = {
                    decision: "link",
                    reason: "conflicting",
                    kind: "contradicts",
                    basis: "inferred",
                    direction: "left_to_right",
                    left_quote: a.quote,
                    left_reference: a.reference,
                    right_quote: b.quote,
                    right_reference: b.reference,
                  };
                  decision = saved;
                } else {
                  assert.equal(stopAt, "review");
                  assert.equal(p.model, "night");
                  assert.deepEqual(evidence.proposal, saved);
                  decision = { decision: "accept", reason: "conflicting" };
                }
                return { payloads: [{ text: JSON.stringify(decision) }] };
              },
            },
          },
        };
        moon.register(api);
        service.start();
        let timer: ReturnType<typeof setTimeout> | undefined;
        try {
          await Promise.race([
            finished,
            new Promise((_, reject) => {
              timer = setTimeout(
                () => reject(new Error("service did not reach " + stopAt)),
                10000,
              );
            }),
          ]);
        } finally {
          clearTimeout(timer);
          await service.stop();
        }
        assert.deepEqual(errors, []);
        if (stopAt === "defer") {
          db.prepare(
            "UPDATE relationship_jobs SET ready_since_ms=1 WHERE state='l2'",
          ).run();
        }
        if (["defer", "propose"].includes(stopAt)) {
          assert.deepEqual(await links(refs[0].reference), []);
        }
      }
      assert.equal(models.length, 3);
      assert.equal(new Set(models).size, 3);
      const directions: string[] = [];
      for (const [i, ref] of refs.entries()) {
        const rows = await links(ref.reference);
        assert.equal(rows.length, 1);
        const row = rows[0];
        assert.equal(row.reference, refs[1 - i].reference);
        assert.deepEqual([row.kind, row.basis, row.disposition], [
          "contradicts",
          "inferred",
          "unresolved",
        ]);
        assert.deepEqual(
          new Set(row.citations.map((c: { quote: string }) => c.quote)),
          new Set(records),
        );
        directions.push(row.direction);
      }
      assert.deepEqual(new Set(directions), new Set(["outgoing", "backlink"]));
      const occurrence = __moonTest.dailySynthesisWindow(
        Date.now(),
        "02:30",
        "Australia/Sydney",
      );
      const counts = db.prepare(
        "SELECT proposer_calls, reviewer_calls FROM relationship_night_jobs WHERE occurrence=?",
      ).get(occurrence.key);
      assert.equal(counts?.proposer_calls, 1);
      assert.equal(counts?.reviewer_calls, 1);
    } finally {
      db.close();
    }
  },
});
