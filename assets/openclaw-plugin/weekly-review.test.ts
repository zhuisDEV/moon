import assert from "node:assert/strict";
import { __moonTest } from "./index.js";

const weekly = {
  enabled: true,
  at: "04:15",
  weekday: "sunday",
  timezone: "Australia/Sydney",
  batch_size: 8,
  max_batches: 3,
  max_model_calls: 5,
};
const config = {
  learning: {
    l1: { enabled: false },
    l2: {
      enabled: false,
      model: "fixture/weekly-primary",
      reasoning: "high",
      fallback_model: "fixture/weekly-fallback",
      fallback_reasoning: "medium",
    },
    weekly,
  },
};
const quoted = "Rowan inspected the original red lighthouse lamp.";
const records = [17, 18].map((id) => ({
  doc_id: id,
  scope: "fixture:site",
  revision: "a".repeat(64),
  reference: "document-" + id,
  kind: "claim",
  text: "inspection",
  originals: [{
    reference: "original-" + id,
    quote: quoted,
    attribution: "Rowan",
    origin: "capture",
  }],
}));
const category = {
  reference: "moon:cat:" + "b".repeat(32),
  revision: 2,
  name: "Lamps",
  members: [17, 18],
};
const topic = {
  topic_id: "fixture-topic",
  revision: "revision-1",
  title: "Lamp inspection",
  inputs: [{ kind: "claim", input_id: "captured-17" }],
  statements: [],
  originals: [{
    revision: "original-17",
    kind: "external_document",
    text: quoted,
  }],
};
const snapshot = {
  scope: "fixture:site",
  records,
  categories: [category],
  topics: [topic],
};
const version = { reference: category.reference, revision: category.revision };
const refine = {
  op: "refine_topic",
  topic_id: topic.topic_id,
  expected_revision: topic.revision,
  interpretations: [{
    text: "Rowan's inspection suggests the lamp was present.",
    input_ids: ["captured-17"],
  }],
};
const proposal = {
  changes: [
    { op: "rename", category: version, name: "Lighthouse lamps" },
    refine,
  ],
  reason: "mixed_reorganisation",
};
const hash = "f".repeat(64);
const prepared = {
  status: "prepared",
  phase: "propose",
  job_id: 31,
  attempt: 1,
  use_fallback: false,
  lease_token: "first-lease",
  snapshot,
};
const reviewed = {
  ...prepared,
  phase: "review",
  lease_token: "next-lease",
  proposal,
  proposal_hash: hash,
};
const time = Date.parse("2026-12-09T00:11:00Z");
type Call = { args: string[]; input?: string; signal?: AbortSignal };
type Model = {
  prompt: string;
  sessionId: string;
  sessionKey: string;
  toolsAllow: string[];
  modelFallbacksOverride: string[];
  sessionPersistence: string;
  disableTools: boolean;
  model: string;
  thinkLevel: string;
  abortSignal: AbortSignal;
};
function harness(
  packets: unknown[],
  respond: (call: Model) => unknown,
  receipt?: (call: Call) => unknown,
) {
  const commands: Call[] = [], models: Model[] = [];
  const api = {
    config: { plugins: { slots: { contextEngine: "legacy" } } },
    pluginConfig: {
      learningEnabled: true,
      moonHome: "/tmp/weekly-fixture-unused",
    },
    runtime: {
      agent: {
        async runEmbeddedAgent(call: Model) {
          models.push(call);
          const result = await respond(call);
          return { payloads: [{ text: JSON.stringify(result) }] };
        },
      },
      system: {
        runCommandWithTimeout(
          args: string[],
          options: { input?: string; signal?: AbortSignal },
        ) {
          const call = { args, ...options };
          commands.push(call);
          const result = args.includes("weekly-prepare")
            ? packets.shift()
            : args.includes("weekly-fail")
            ? { status: "retry" }
            : receipt?.(call) ?? { status: "unchanged" };
          assert(result, "unexpected command");
          return { code: 0, stdout: JSON.stringify(result), stderr: "" };
        },
      },
    },
  };
  const run = (signal?: AbortSignal, configOverride: unknown = config) =>
    __moonTest.runWeeklyReview(
      api,
      __moonTest.resolveSettings(api),
      configOverride,
      time,
      signal,
    );
  return { api, run, commands, models };
}
const actions = (c: Call[]) =>
  c.map((x) => x.args[x.args.indexOf("learning") + 1]);

Deno.test("weekly civil dates catch up across year changes, repeated hours and skipped hours", () => {
  const window = (stamp: string, zone: string, hour: string) =>
    __moonTest.dailySynthesisWindow(Date.parse(stamp), hour, zone, "sunday");
  assert.deepEqual(window("2027-01-01T19:00:00Z", "UTC", "03:00"), {
    key: "2026-12-27",
    cutoffMs: Date.parse("2026-12-27T03:00:00Z"),
  });
  const sydney = (stamp: string) => window(stamp, "Australia/Sydney", "02:30");
  assert.equal(sydney("2026-10-03T16:05:00Z").key, "2026-09-27");
  const skipped = {
    key: "2026-10-04",
    cutoffMs: Date.parse("2026-10-03T16:30:00Z"),
  };
  assert.deepEqual(sydney("2026-10-03T16:31:00Z"), skipped);
  assert.deepEqual(sydney("2026-10-08T21:30:00Z"), skipped);
  const folded = sydney("2026-04-04T16:35:00Z");
  assert.equal(folded.key, "2026-04-05");
  assert.deepEqual(sydney("2026-04-05T06:05:00Z"), folded);
  // New York chooses the earlier instance. The clock folding back to 01:05
  // must never reopen the previous week's window.
  assert.deepEqual(
    window("2026-11-01T05:45:00Z", "America/New_York", "01:30"),
    window("2026-11-01T06:05:00Z", "America/New_York", "01:30"),
  );
});

Deno.test("weekly proposer and independent reviewer use the configured L2 route with nighttime learning disabled", async () => {
  const worker = harness([prepared, reviewed], (call) => {
    assert.equal(call.model, "weekly-primary");
    assert.equal(call.thinkLevel, "high");
    assert.equal(call.sessionPersistence, "detached");
    assert.deepEqual(call.toolsAllow, []);
    assert.deepEqual(call.modelFallbacksOverride, []);
    assert(call.disableTools);
    assert(
      !call.prompt.includes("first-lease") &&
        !call.prompt.includes("next-lease"),
    );
    const evidence = JSON.parse(
      call.prompt.split("Weekly evidence (JSON):\n")[1],
    );
    assert.deepEqual(evidence.records, records);
    assert.deepEqual(evidence.topics[0].originals, topic.originals);
    if (evidence.proposal) {
      assert.deepEqual(evidence.proposal, proposal);
      assert.equal(evidence.proposal_hash, hash);
      return { decision: "accept" };
    }
    return proposal;
  }, (call) => {
    const data = JSON.parse(call.input!);
    if (call.args.includes("weekly-propose")) {
      assert.deepEqual(data, proposal);
      return { status: "review" };
    }
    assert.deepEqual(data, { decision: "accept", proposal_hash: hash });
    assert(call.args.includes("next-lease"));
    return { status: "applied" };
  });
  await worker.run();
  assert.deepEqual(actions(worker.commands), [
    "weekly-prepare",
    "weekly-propose",
    "weekly-prepare",
    "weekly-review",
  ]);
  const args = worker.commands[0].args;
  const get = (flag: string) => args[args.indexOf(flag) + 1];
  assert.equal(get("--before-ms"), String(Date.parse("2026-12-05T17:15:00Z")));
  assert.equal(get("--occurrence"), "2026-12-06");
  assert.equal(get("--batch-size"), "8");
  assert.equal(get("--max-batches"), "3");
  assert.equal(get("--max-calls"), "5");
  assert.notEqual(worker.models[0].sessionKey, worker.models[1].sessionKey);
  assert.notEqual(worker.models[0].sessionId, worker.models[1].sessionId);
});

Deno.test("weekly no-op, already allocated budget and disabled service do not dispatch extra calls", async () => {
  const stable = harness([prepared, { status: "budget" }, { status: "busy" }, {
    status: "idle",
  }], () => ({ changes: [], reason: "unchanged" }));
  await stable.run();
  await stable.run();
  await stable.run();
  await stable.run();
  await stable.run(undefined, {
    learning: { ...config.learning, weekly: { ...weekly, enabled: false } },
  });
  await stable.run(undefined, { learning: { l1: {}, l2: {} } });
  assert.deepEqual(actions(stable.commands), [
    "weekly-prepare",
    "weekly-propose",
    "weekly-prepare",
    "weekly-prepare",
    "weekly-prepare",
  ]);
  assert.equal(stable.models.length, 1);
});

Deno.test("weekly review refuses stale references, foreign records, forged authority and reviewer edits", async () => {
  for (
    const [packet, result, count] of [
      [
        {
          ...prepared,
          snapshot: {
            ...snapshot,
            records: [{ ...records[0], scope: "fixture:other" }],
          },
        },
        proposal,
        0,
      ],
      [prepared, {
        changes: [{ op: "create", name: "Lamps", members: [99] }],
        reason: "clearer_navigation",
      }, 1],
      [prepared, {
        changes: [{ ...refine, expected_revision: "old-revision" }],
        reason: "clarified_scope",
      }, 1],
      [prepared, {
        changes: [{
          ...refine,
          interpretations: [{ text: "Inference", input_ids: ["other-topic"] }],
        }],
        reason: "clarified_scope",
      }, 1],
      [prepared, { ...proposal, scope: "fixture:other" }, 1],
      [prepared, { changes: [], reason: "arbitrary model text" }, 1],
      [reviewed, { decision: "accept", proposal_hash: "forged" }, 1],
      [{ ...reviewed, proposal_hash: "arbitrary" }, { decision: "accept" }, 0],
    ] as const
  ) {
    const worker = harness([packet], () => result);
    await assert.rejects(() => worker.run());
    assert.equal(worker.models.length, count);
    assert.deepEqual(actions(worker.commands), [
      "weekly-prepare",
      "weekly-fail",
    ]);
    assert(!worker.commands[1].input);
  }
});

Deno.test("weekly model failures spend exactly one lease and a permitted retry can use L2 fallback", async () => {
  const bad = harness([prepared], () => {
    throw new Error("synthetic provider detail");
  });
  await assert.rejects(() => bad.run());
  assert.equal(bad.models.length, 1);
  assert(bad.commands.at(-1)!.args.includes("--retry-fallback"));
  const retry = harness(
    [{ ...prepared, attempt: 2, use_fallback: true }],
    () => ({ changes: [], reason: "unchanged" }),
  );
  await retry.run();
  assert.equal(retry.models[0].model, "weekly-fallback");
  assert.equal(retry.models[0].thinkLevel, "medium");
  const replacement = harness([{
    ...prepared,
    attempt: 2,
    use_fallback: false,
  }], () => ({ changes: [], reason: "unchanged" }));
  await replacement.run();
  assert.equal(replacement.models[0].model, "weekly-primary");
});

Deno.test("restarted reviewer can reject a saved set and cancellation releases only the owned lease", async () => {
  const controller = new AbortController();
  const first = harness([reviewed], (call) => {
    assert.equal(call.abortSignal, controller.signal);
    controller.abort();
    return { decision: "accept" };
  });
  await assert.rejects(() => first.run(controller.signal));
  assert.deepEqual(actions(first.commands), ["weekly-prepare", "weekly-fail"]);
  assert(!first.commands[1].args.includes("--retry-fallback"));
  assert(first.commands[1].args.includes("next-lease"));
  assert.equal(first.commands[1].signal, undefined);
  const second = harness(
    [{ ...reviewed, lease_token: "resumed-lease", attempt: 2 }],
    () => ({ decision: "reject" }),
    (call) => {
      assert(call.args.includes("resumed-lease"));
      assert.deepEqual(JSON.parse(call.input!), {
        decision: "reject",
        proposal_hash: hash,
      });
      return { status: "rejected" };
    },
  );
  await second.run();
  assert.deepEqual(actions(second.commands), [
    "weekly-prepare",
    "weekly-review",
  ]);
});
