import assert from "node:assert/strict";
import { __moonTest } from "./index.js";

const first = "project:survey";
const second = "project:survey:南";
const quote = "The baseline marker is green.";
const claim = "scl_" + "a".repeat(32);
const hash = "f".repeat(64);
const argument = (args: string[], flag: string) => args[args.indexOf(flag) + 1];
type Call = { args: string[]; input?: string; signal?: AbortSignal };
type Model = {
  model: string;
  sessionId: string;
  sessionPersistence: string;
  prompt: string;
  disableTools: boolean;
  disableMessageTool: boolean;
};

function fixture() {
  const commands: Call[] = [], models: Model[] = [], logs: string[] = [];
  const learning = {
    auto_process_scopes: [first, second] as unknown,
    l1: {
      enabled: true,
      model: "fixture/extract",
      fallback_enabled: false,
      fallback_model: "fixture/backup",
    },
    l2: {
      enabled: true,
      model: "fixture/compile",
      fallback_enabled: false,
      daily_at: "03:00",
      timezone: "Australia/Sydney",
    },
  };
  const responses = {
    prepare(scope: string, topic: boolean): unknown {
      return {
        schema_version: 1,
        status: "prepared",
        job_id: (topic ? "tcj_" : "slj_") + "1".repeat(32),
        lease_token: (topic ? "tct_" : "slt_") + "2".repeat(32),
        ...topic
          ? {
            topic: { scope, topic_id: "top_" + "3".repeat(32) },
            inputs: [{
              input_id: claim,
              kind: "claim",
              claim_kind: "author_statement",
              content: quote,
            }],
          }
          : { source: { scope, content: quote } },
      };
    },
    answer(model: string): unknown {
      return model === "extract"
        ? { schema_version: 1, claims: [{ quote }] }
        : {
          schema_version: 1,
          review_complete: true,
          statements: [{ kind: "fact", text: quote, input_ids: [claim] }],
        };
    },
  };
  const api = {
    pluginConfig: {
      moonHome: "/tmp/synthetic-auto-knowledge",
      learningEnabled: true as boolean | undefined,
    },
    logger: {
      info: (line: string) => logs.push(line),
      error: (line: string) => logs.push(line),
    },
    runtime: {
      system: {
        runCommandWithTimeout(args: string[], options: Omit<Call, "args">) {
          commands.push({ args, ...options });
          const result = args.includes("config")
            ? { learning }
            : args.includes("prepare")
            ? responses.prepare(
              argument(args, "--scope"),
              args.includes("topic"),
            )
            : args.includes("submit")
            ? {
              schema_version: 1,
              status: "review",
              job_id: argument(args, "--job-id"),
              result_hash: hash,
            }
            : { status: "idle" };
          return { code: 0, stdout: JSON.stringify(result) };
        },
      },
      agent: {
        async runEmbeddedAgent(params: Model) {
          models.push(params);
          const output = await responses.answer(params.model);
          return { payloads: [{ text: JSON.stringify(output) }] };
        },
      },
    },
  };
  const stages = { relationships: true, l1: false, l2: false };
  const worker = __moonTest.createLearningScheduler(api, undefined, stages);
  const calls = (verb: string) => commands.filter((c) => c.args.includes(verb));
  return { api, worker, calls, models, logs, learning, responses };
}

Deno.test("one enrolled source or topic per tick goes to independent review in scope order", async () => {
  const f = fixture();
  for (let i = 1; i <= 4; i++) {
    await Promise.all([f.worker.tick(), f.worker.tick()]);
    assert.equal(f.calls("prepare").length, i);
    assert.equal(f.calls("submit").length, i);
  }
  assert.deepEqual(
    f.calls("prepare").map(({ args }) => [
      argument(args, "--scope"),
      args.includes("topic") ? "topic" : "source",
    ]),
    [
      [first, "source"],
      [first, "topic"],
      [second, "source"],
      [second, "topic"],
    ],
  );
  assert.deepEqual(f.models.map((m) => m.model), [
    "extract",
    "compile",
    "extract",
    "compile",
  ]);
  assert.equal(new Set(f.models.map((m) => m.sessionId)).size, 4);
  for (const model of f.models) {
    assert.equal(model.sessionPersistence, "detached");
    assert(model.disableTools && model.disableMessageTool);
    assert(
      model.prompt.includes(quote) && !model.prompt.includes("lease_token"),
    );
  }
  for (const { args, input } of f.calls("submit")) {
    assert(args.includes("--allow-model-review"));
    assert(args.includes("--home") && args.includes("--database"));
    assert(!args.includes("--key"));
    assert.deepEqual(
      JSON.parse(input!),
      f.responses.answer(args.includes("topic") ? "compile" : "extract"),
    );
  }
  assert.equal(f.calls("knowledge-prepare").length, 4);
  assert.equal(
    f.calls("accept").length + f.calls("knowledge-decide").length,
    0,
  );
  assert(!f.logs.join("").includes(first) && !f.logs.join("").includes(quote));
});

Deno.test("the worker requires explicit learning, a home, both stages and a bounded list of exact scopes", async () => {
  for (
    const scopes of [
      undefined,
      [],
      first,
      ["*"],
      [first, first],
      [first, "--all"],
      [first, "project:?"],
      [first, " leading"],
      [first, "bad\nname"],
      ["月".repeat(86)],
      Array.from({ length: 17 }, (_, i) => "project:" + i),
    ]
  ) {
    const f = fixture();
    f.learning.auto_process_scopes = scopes;
    await f.worker.tick();
    assert.equal(f.calls("prepare").length, 0);
    assert.equal(f.calls("config").length, 1);
    assert.equal(f.models.length, 0);
  }
  for (const disabled of ["implicit", "off", "home", "l1", "l2"]) {
    const f = fixture();
    if (disabled === "implicit") f.api.pluginConfig.learningEnabled = undefined;
    if (disabled === "off") f.api.pluginConfig.learningEnabled = false;
    if (disabled === "home") f.api.pluginConfig.moonHome = "";
    if (disabled === "l1") f.learning.l1.enabled = false;
    if (disabled === "l2") f.learning.l2.enabled = false;
    await f.worker.tick();
    assert.equal(f.calls("prepare").length, 0);
    assert.equal(f.models.length, 0);
  }
});

Deno.test("idle and blocked queues rotate without a model call or a second config read", async () => {
  const f = fixture();
  for (const status of ["idle", "blocked", "busy", "input_too_large"]) {
    f.responses.prepare = () => ({ schema_version: 1, status });
    await f.worker.tick();
  }
  assert.equal(f.calls("config").length, 4);
  assert.equal(f.calls("prepare").length, 4);
  assert.equal(f.models.length, 0);
  assert.deepEqual(f.logs, []);
});

Deno.test("scope changes, fabricated claims and provider failures release only the active proposal lease", async () => {
  for (
    const cause of [
      "mismatch",
      "revoked",
      "fallback",
      "submit",
      "quote",
      "model",
    ]
  ) {
    const f = fixture();
    const { prepare, answer } = f.responses;
    f.learning.l1.fallback_enabled = cause === "fallback";
    f.responses.prepare = (scope, topic) => {
      if (cause === "revoked") f.learning.auto_process_scopes = [second];
      return prepare(cause === "mismatch" ? second : scope, topic);
    };
    f.responses.answer = (model) => {
      if (cause === "submit" || cause === "fallback") {
        f.learning.auto_process_scopes = [second];
      }
      if (cause === "fallback" || cause === "model") {
        throw Error("sensitive provider body");
      }
      if (cause === "quote") {
        return { schema_version: 1, claims: [{ quote: "Invented" }] };
      }
      return answer(model);
    };
    await f.worker.tick();
    assert.equal(f.calls("submit").length, 0);
    assert.equal(
      f.models.length,
      ["revoked", "mismatch"].includes(cause) ? 0 : 1,
    );
    const failed = f.calls("fail");
    assert.equal(failed.length, 1);
    assert.equal(argument(failed[0].args, "--scope"), first);
    assert.equal(
      argument(failed[0].args, "--lease-token"),
      "slt_" + "2".repeat(32),
    );
    assert.equal(failed[0].signal, undefined);
    assert.equal(f.calls("knowledge-prepare").length, 1);
    assert(
      !f.logs.join("").includes("sensitive") &&
        !f.logs.join("").includes(first),
    );
  }
});

Deno.test("stopping an automatic proposal releases the lease without submitting or starting review", async () => {
  const f = fixture();
  const started = Promise.withResolvers<void>();
  const reply = Promise.withResolvers<unknown>();
  f.responses.answer = () => {
    started.resolve();
    return reply.promise;
  };
  const pending = f.worker.tick();
  await started.promise;
  const stopped = f.worker.stop();
  reply.resolve({ schema_version: 1, claims: [{ quote }] });
  await Promise.all([pending, stopped]);
  assert.equal(
    f.calls("submit").length + f.calls("knowledge-prepare").length,
    0,
  );
  const [failure] = f.calls("fail");
  assert.equal(argument(failure.args, "--error-code"), "interrupted");
  assert.equal(failure.signal, undefined);
  assert.deepEqual(f.logs, []);
});
