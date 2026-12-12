import assert from "node:assert/strict";
import { __moonTest as moon } from "./index.js";

const limits = { intake: 64, links: 24, knowledge: 8, review: 32 };
const scope = "project:field";
const quote = "The north marker is yellow.";
const job = {
  status: "prepared",
  job_id: "slj_" + "a".repeat(32),
  schema_version: 1,
  lease_token: "slt_" + "b".repeat(32),
  source: { scope, content: quote },
};
const stages = { l1: true, l2: true, relationships: true, weekly: true };
const arg = (args: string[], flag: string) => args[args.indexOf(flag) + 1];

function fixture(daily: unknown = limits) {
  const route = {
    enabled: true,
    model: "fixture/primary",
    fallback_model: "fixture/backup",
  };
  const config = {
    learning: {
      daily_calls: daily,
      auto_process_scopes: [scope],
      l1: route,
      l2: {
        ...route,
        daily_at: "03:00",
        timezone: "Australia/Sydney",
        batch_size: 32,
        max_input_chars: 64000,
      },
      weekly: {
        enabled: true,
        weekday: "sunday",
        at: "04:00",
        timezone: "Australia/Sydney",
        batch_size: 8,
        max_batches: 4,
        max_model_calls: 8,
      },
    },
  };
  const commands: string[][] = [], models: string[] = [], logs: string[] = [];
  const replies = {
    command(_args: string[]): unknown {
      return { status: "daily_limit", schema_version: 1 };
    },
    model(_model: string): unknown {
      return { unexpected: "invalid output" };
    },
  };
  const api = {
    pluginConfig: {
      learningEnabled: true,
      moonHome: "/tmp/synthetic-daily-calls",
    },
    logger: { error: (message: string) => logs.push(message), info() {} },
    runtime: {
      system: {
        runCommandWithTimeout(args: string[]) {
          commands.push(args);
          return {
            code: 0,
            stdout: JSON.stringify(
              args.includes("config") ? config : replies.command(args),
            ),
          };
        },
      },
      agent: {
        runEmbeddedAgent({ model }: { model: string }) {
          models.push(model);
          return { payloads: [{ text: JSON.stringify(replies.model(model)) }] };
        },
      },
    },
  };
  const worker = moon.createLearningScheduler(api, undefined, stages);
  return { api, commands, models, logs, config, replies, worker };
}

Deno.test("each automatic queue sends its own limit and yields cleanly without a lease", async () => {
  const f = fixture({ ...limits, intake: 0, review: 10000 });
  await f.worker.tick();
  await f.worker.tick();
  assert.deepEqual(f.models, []);
  assert.deepEqual(f.logs, []);
  const jobs = f.commands.filter((c) => !c.includes("config"));
  for (const i of [0, 1]) {
    const round = jobs.slice(i * 7, (i + 1) * 7);
    assert.deepEqual(
      round.map((c) => c.slice(-2)),
      [0, 10000, 24, 10000, 8, 10000, 10000].map(
        (n) => ["--worker-limit", String(n)],
      ),
    );
    assert(round[0].includes("l1-prepare"));
    assert(round[1].includes("--run-key"));
    assert.equal(arg(round[2], "--stage"), "l1");
    assert.equal(arg(round[3], "--stage"), "l2");
    assert(round[4].includes(i ? "topic" : "source"));
    assert(round[5].includes("knowledge-prepare"));
    assert(round[6].includes("weekly-prepare"));
  }
  assert.equal(jobs.length, 14);
});

Deno.test("malformed worker limits prevent preparation even in unrelated queues", async () => {
  for (
    const invalid of [
      null,
      [],
      {},
      { intake: 1, links: 2, knowledge: 3 },
      { ...limits, extra: 3 },
      ...[-1, 1.2, 10001, "3", true, null].map((review) => ({
        ...limits,
        review,
      })),
    ]
  ) {
    const f = fixture(invalid);
    await f.worker.tick();
    assert.equal(f.commands.length, 1);
    assert(f.commands[0].includes("config"));
    assert.equal(f.models.length, 0);
    assert(
      f.logs.some((l) => l.includes("phase=config code=invalid_response")),
    );
  }
});

Deno.test("invalid output needs a distinct fallback reservation and denials preserve the primary error", async () => {
  for (
    const reservation of [
      { status: "reserved" },
      { status: "daily_limit" },
      { status: "reserved", ignored: true },
      { status: "idle" },
      null,
      "failed",
    ]
  ) {
    const f = fixture();
    f.replies.command = (args) => {
      if (args.includes("reserve-fallback")) {
        if (reservation === "failed") throw Error("sensitive details");
        return reservation;
      }
      assert.fail("unexpected command");
    };
    const settings = moon.stageSettings(
      moon.resolveSettings(f.api),
      f.config,
      "l1",
      "links",
    );
    f.replies.model = (model) =>
      model === "primary"
        ? { invalid: true }
        : { decision: "none", reason: "spurious_similarity" };
    const call = () =>
      moon.runModelWithFallback(f.api, settings, "Synthetic input", {
        validateOutput: (text: string) => moon.linkProposal(text, {}, false),
      });
    if (
      typeof reservation === "object" && reservation?.status === "reserved" &&
      !("ignored" in reservation)
    ) {
      assert.equal((await call()).modelRoute, "fallback");
      assert.deepEqual(f.models, ["primary", "backup"]);
    } else {
      await assert.rejects(call(), (error: Error) => {
        assert(!error.message.includes("sensitive details"));
        if (
          typeof reservation === "object" &&
          reservation?.status === "daily_limit"
        ) {
          assert.equal(moon.failureDiagnostic(error).phase, "normalise");
          assert(!error.message.includes("and fallback"));
        }
        return true;
      });
      assert.deepEqual(f.models, ["primary"]);
    }
    assert.equal(f.commands.length, 1);
    assert.deepEqual(f.commands[0].slice(-6), [
      "learning",
      "reserve-fallback",
      "--kind",
      "links",
      "--worker-limit",
      "24",
    ]);
    assert(
      f.commands[0].includes("--home") && f.commands[0].includes("--database"),
    );
  }
});

Deno.test("source fallback rechecks enrolment after reserving and refuses revoked data", async () => {
  const f = fixture();
  f.replies.command = (args) => {
    if (args.includes("prepare") && args.includes("source")) return job;
    if (args.includes("reserve-fallback")) {
      f.config.learning.auto_process_scopes = [];
      return { status: "reserved" };
    }
    if (args.includes("fail")) return { status: "queued" };
    return { status: "daily_limit", schema_version: 1 };
  };
  await f.worker.tick();
  assert.deepEqual(f.models, ["primary"]);
  const reservation = f.commands.findIndex((c) =>
    c.includes("reserve-fallback")
  );
  assert(reservation > 0);
  assert.deepEqual(f.commands[reservation].slice(-4), [
    "--kind",
    "knowledge",
    "--worker-limit",
    "8",
  ]);
  assert(f.commands[reservation + 1].includes("config"));
  assert(f.commands[reservation + 2].includes("fail"));
  assert(!f.commands.some((c) => c.includes("submit")));
});

Deno.test("explicit source tools and legacy workers keep their existing fallback path", async () => {
  for (const manual of [false, true]) {
    const f = fixture();
    if (!manual) Reflect.deleteProperty(f.config.learning, "daily_calls");
    f.replies.command = (args) => {
      if (args.includes("prepare") && args.includes("source")) return job;
      if (args.includes("submit")) {
        return {
          schema_version: 1,
          status: "review",
          job_id: job.job_id,
          result_hash: "1".repeat(64),
        };
      }
      if (args.includes("--run-key")) return { status: "empty" };
      return { status: "idle" };
    };
    f.replies.model = (model) =>
      model === "primary" ? {} : { schema_version: 1, claims: [{ quote }] };
    if (manual) {
      const tool = moon.createSourceLearningTool(f.api, {
        senderIsOwner: true,
        assertInvocationCurrent() {},
      });
      assert(tool);
      await tool.execute("manual", { scope }, undefined);
    } else await f.worker.tick();
    assert.deepEqual(f.logs, []);
    assert.deepEqual(f.models, ["primary", "backup"]);
    assert(
      !f.commands.some((c) =>
        c.includes("--worker-limit") || c.includes("reserve-fallback")
      ),
    );
    assert.equal(f.commands.filter((c) => c.includes("submit")).length, 1);
  }
});

Deno.test("a weekly fallback already owns its own counted lease", async () => {
  const f = fixture();
  f.replies.command = (args) => {
    if (args.includes("weekly-prepare")) {
      return {
        status: "prepared",
        job_id: 1,
        attempt: 2,
        phase: "propose",
        lease_token: "lease",
        use_fallback: true,
        snapshot: {
          scope,
          records: [{
            scope,
            doc_id: 1,
            revision: "r1",
            originals: [{ reference: "ref", quote }],
          }],
          categories: [],
          topics: [],
        },
      };
    }
    return { status: "unchanged" };
  };
  f.replies.model = () => ({ reason: "unchanged", changes: [] });
  await moon.runWeeklyReview(
    f.api,
    moon.resolveSettings(f.api),
    f.config,
    Date.now(),
    new AbortController().signal,
  );
  assert.deepEqual(f.models, ["backup"]);
  assert.equal(f.commands.length, 2);
  assert.deepEqual(f.commands[0].slice(-2), ["--worker-limit", "32"]);
  assert(
    f.commands[1].includes("weekly-propose") &&
      !f.commands[1].includes("--worker-limit"),
  );
});
