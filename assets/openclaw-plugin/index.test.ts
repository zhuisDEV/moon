import {
  assembleModel,
  hookModel,
  modelRunner,
  savedEnvelope,
} from "./recall-fixture.ts";
import moonPlugin, { __moonTest } from "./index.js";
import { EventEmitter } from "node:events";
import { mock } from "node:test";
import type { spawn } from "node:child_process";

const TEST_READERS = ["discord:111111111111111111"];
const testAudience = {
  code: 0,
  stdout: JSON.stringify({
    audience: TEST_READERS,
    owners: TEST_READERS,
    sender: TEST_READERS[0],
  }),
  stderr: "",
};
const testScope = "private:" + "a".repeat(64);
const METRIC_REQUEST_ID = "0123456789abcdef0123456789abcdef";

async function optionalTestEnv(name: string) {
  const permission = await Deno.permissions.query({
    name: "env",
    variable: name,
  });
  return permission.state === "granted" ? Deno.env.get(name) : undefined;
}

const realMoonBinary = await optionalTestEnv("MOON_TEST_BINARY");
const realMoonHome = await optionalTestEnv("MOON_TEST_HOME");
const requireRealMoon =
  await optionalTestEnv("MOON_REQUIRE_REAL_BINARY") === "1";
if (requireRealMoon && (!realMoonBinary || !realMoonHome)) {
  throw new Error(
    "required real-binary tests need MOON_TEST_BINARY and MOON_TEST_HOME",
  );
}
const realMoonConfig = realMoonBinary && realMoonHome
  ? { binary: realMoonBinary, home: realMoonHome }
  : null;

function acceptedParams(
  messages: Array<Record<string, unknown>>,
  sessionKey = "agent:main:discord:channel:123",
) {
  const admission = {
    agentId: "main",
    sessionId: "session-1",
    sessionKey,
    storePath: "/tmp/openclaw-agent.sqlite",
    generation: "generation-1",
    entryId: "user-1",
    idempotencyKey: "host-test-admission",
    rawSeq: 1,
    effectiveParentId: null,
    activeMessagePosition: 0,
    logicalTurnId: "turn-1",
    role: "user",
  };
  return {
    advancementKey: "advancement-1",
    admission,
    terminal: { ...admission, entryId: "assistant-1", rawSeq: 2 },
    sessionId: admission.sessionId,
    sessionKey: admission.sessionKey,
    messages,
  };
}

function metricsEnvelope(packet: string | null) {
  return JSON.stringify(savedEnvelope(packet));
}

function learningConfig(l1 = {}, l2 = {}) {
  return {
    path: "/tmp/moon-home/moon.toml",
    present: true,
    learning: {
      observation_ttl_hours: 24,
      l1: { enabled: true, ...l1 },
      l2: {
        enabled: false,
        daily_at: "03:00",
        timezone: "Australia/Sydney",
        batch_size: 32,
        max_input_chars: 64_000,
        max_batches_per_day: 8,
        max_actions: 16,
        ...l2,
      },
    },
  };
}

function assert(
  condition: unknown,
  message = "assertion failed",
): asserts condition {
  if (!condition) {
    throw new Error(message);
  }
}

function assertEquals(actual: unknown, expected: unknown) {
  const left = JSON.stringify(actual);
  const right = JSON.stringify(expected);
  if (left !== right) {
    throw new Error(`expected ${right}, got ${left}`);
  }
}

function createApi(
  result: { code: number; stdout: string; stderr: string },
  calls: Array<{ argv: string[]; timeoutMs: number; input?: string }>,
  overrides: Record<string, unknown> = {},
  embeddedRunner?: (params: Record<string, unknown>) => unknown,
) {
  return {
    config: {
      agents: {
        defaults: {
          model: {
            primary: "vllm/local-primary",
            fallbacks: ["openai/remote-fallback"],
          },
        },
      },
    },
    pluginConfig: {
      moonPath: "/tmp/bin/moon",
      moonHome: "/tmp/moon-home",
      mode: "lexical",
      embeddingEnabled: false,
      ...overrides,
    },
    resolvePath(value: string) {
      return value;
    },
    runtime: {
      system: {
        runCommandWithTimeout(
          argv: string[],
          options: { timeoutMs: number; input?: string; signal?: AbortSignal },
        ): typeof result | Promise<typeof result> {
          if (argv.includes("reply-history")) {
            return { code: 0, stdout: '{"received":true}', stderr: "" };
          }
          if (argv.includes("audience")) return testAudience;
          calls.push({
            argv,
            timeoutMs: options.timeoutMs,
            input: options.input,
          });
          return result;
        },
      },
      agent: {
        runEmbeddedAgent: embeddedRunner ?? modelRunner(),
      },
    },
    logger: {
      error() {},
    },
  };
}

Deno.test("adapter retrieves and injects context before the latest user message", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const packet = "Useful context";
  const api = createApi(
    { code: 0, stdout: metricsEnvelope(packet), stderr: "" },
    calls,
  );
  const engine = __moonTest.createMoonContextEngine(api);
  const messages = [
    { role: "assistant", content: [{ type: "text", text: "Earlier answer" }] },
    { role: "user", content: [{ type: "text", text: "Recall SQLite plan" }] },
  ];

  const result = await engine.assemble({
    messages,
    runtimeSettings: assembleModel,
    sessionKey: "agent:main:synthetic",
  });
  assertEquals(calls.length, 2);
  assertEquals(
    calls[0].argv.slice(0, 9),
    [
      "/tmp/bin/moon",
      "--home",
      "/tmp/moon-home",
      "--database",
      "/tmp/moon-home/state/moon.sqlite",
      "--dimensions",
      "384",
      "--json",
      "recall-candidates",
    ],
  );
  assertEquals(JSON.parse(calls[0].input!), [{
    text: "Recall SQLite plan",
    temporal: false,
  }]);
  assert(!calls[0].argv.includes("Recall SQLite plan"));
  assert(calls[0].argv.includes("--audience-json"));
  assert(calls[1].argv.includes("mark-injection"));
  assert(calls[1].argv.includes("--injected"));
  assert(calls[1].argv.includes(METRIC_REQUEST_ID));
  assertEquals(result.messages.length, 3);
  assertEquals(result.messages[1].role, "assistant");
  assert(result.messages[1].content[0].text.includes(packet));
  assertEquals(result.messages[2].role, "user");
  assert(engine.info.ownsCompaction === false);
});

Deno.test("adapter fails open without changing messages", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const api = createApi(
    { code: 1, stdout: "", stderr: "database unavailable" },
    calls,
  );
  const engine = __moonTest.createMoonContextEngine(api);
  const messages = [
    { role: "user", content: [{ type: "text", text: "Recall history" }] },
  ];
  const result = await engine.assemble({
    messages,
    runtimeSettings: assembleModel,
    sessionKey: "agent:main:synthetic",
  });
  assertEquals(result.messages, messages);
  assertEquals(calls.length, 1);
});

Deno.test("adapter skips retrieval for greetings and empty packets", async () => {
  const greetingCalls: Array<
    { argv: string[]; timeoutMs: number; input?: string }
  > = [];
  const greetingApi = createApi(
    { code: 0, stdout: "unused", stderr: "" },
    greetingCalls,
  );
  const greetingEngine = __moonTest.createMoonContextEngine(
    greetingApi,
  );
  const greetingMessages = [
    { role: "user", content: [{ type: "text", text: "Hi lilac" }] },
  ];
  const greeting = await greetingEngine.assemble({
    runtimeSettings: assembleModel,
    sessionKey: "agent:main:synthetic",
    messages: greetingMessages,
  });
  assertEquals(greeting.messages, greetingMessages);
  assertEquals(greetingCalls.length, 0);

  const emptyCalls: Array<
    { argv: string[]; timeoutMs: number; input?: string }
  > = [];
  const emptyApi = createApi(
    { code: 0, stdout: metricsEnvelope(null), stderr: "" },
    emptyCalls,
  );
  const emptyEngine = __moonTest.createMoonContextEngine(emptyApi);
  const emptyMessages = [
    {
      role: "user",
      content: [{ type: "text", text: "Unrelated obscure subject" }],
    },
  ];
  const empty = await emptyEngine.assemble({
    runtimeSettings: assembleModel,
    sessionKey: "agent:main:synthetic",
    messages: emptyMessages,
  });
  assertEquals(empty.messages, emptyMessages);
  assertEquals(emptyCalls.length, 2);
  assert(emptyCalls[1].argv.includes("mark-injection"));
  assert(!emptyCalls[1].argv.includes("--injected"));
});

Deno.test("adapter delegates compaction to OpenClaw", async () => {
  const params = {
    sessionId: "session-compact",
    sessionFile: "/tmp/session-compact.jsonl",
    force: true,
    runtimeContext: { agentHarnessId: "openclaw" },
  };
  let delegated: unknown = null;
  const result = await __moonTest.delegateCompaction(
    params,
    () =>
      Promise.resolve({
        delegateCompactionToRuntime(received: unknown) {
          delegated = received;
          return {
            ok: true,
            compacted: true,
            result: { tokensBefore: 100, tokensAfter: 20 },
          };
        },
      }),
  );
  assertEquals(delegated, params);
  assertEquals(result.compacted, true);
});

Deno.test("adapter refuses unsafe generic compaction for a native harness", async () => {
  let loaded = false;
  const result = await __moonTest.delegateCompaction(
    {
      sessionId: "session-codex",
      sessionFile: "/tmp/session-codex.jsonl",
      force: true,
      runtimeContext: { agentHarnessId: "codex" },
    },
    () => {
      loaded = true;
      return Promise.resolve({});
    },
  );
  assertEquals(loaded, false);
  assertEquals(result.ok, true);
  assertEquals(result.compacted, false);
  assert(String(result.reason).includes("native automatic compaction"));
});

Deno.test("adapter records content-free compaction metrics", async () => {
  const calls: Record<string, unknown>[] = [];
  const api = createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
    { mode: "hybrid" },
  );
  const settings = __moonTest.resolveSettings(api);
  const worker = {
    request(operation: Record<string, unknown>) {
      calls.push(operation);
      return { event_id: METRIC_REQUEST_ID };
    },
  };
  const outcome = await __moonTest.observeCompaction(
    api,
    settings,
    { runtimeContext: { agentHarnessId: "openclaw" } },
    worker,
    () =>
      Promise.resolve({
        ok: true,
        compacted: true,
        result: { tokensBefore: 100, tokensAfter: 20 },
      }),
  );
  assertEquals(outcome.compacted, true);
  assertEquals(calls.length, 1);
  assertEquals(calls[0].op, "runtime_metric");
  assertEquals(calls[0].event_kind, "compaction");
  assertEquals(calls[0].compacted, true);
  assertEquals(calls[0].tokens_before, 100);
  assertEquals(calls[0].tokens_after, 20);
  assert(!("sessionId" in calls[0]));
});

Deno.test("adapter records one completed turn and distills a validated durable memory", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  let modelCalls = 0;
  const user = {
    role: "user",
    timestamp: 100,
    content: [{ type: "text", text: "I prefer concise answers." }],
  };
  const assistant = {
    role: "assistant",
    timestamp: 200,
    content: [{
      type: "text",
      text: "Understood. I will keep answers concise.",
    }],
  };
  const preview = __moonTest.acceptedTurnFromParams(
    acceptedParams([user, assistant]),
  );
  assert(preview);
  const expectedEvidenceId = preview.evidenceSessionId;
  const baseApi = createApi(
    { code: 0, stdout: "", stderr: "" },
    calls,
    {
      learningEnabled: true,
      primaryModel: "vllm/qwen3.8-27b-uncensored-fp8",
      fallbackModel: "openai/gpt-5.6-luna",
      primaryReasoning: "high",
      fallbackReasoning: "medium",
    },
  );
  const api = {
    ...baseApi,
    runtime: {
      ...baseApi.runtime,
      system: {
        runCommandWithTimeout(
          argv: string[],
          options: { timeoutMs: number; input?: string },
        ) {
          if (argv.includes("reply-history")) {
            return { code: 0, stdout: '{"received":true}', stderr: "" };
          }
          if (argv.includes("audience")) return testAudience;
          calls.push({
            argv,
            timeoutMs: options.timeoutMs,
            input: options.input,
          });
          if (argv.includes("record")) {
            return {
              code: 0,
              stdout: JSON.stringify({
                session_id: expectedEvidenceId,
                scope: testScope,
                changed: true,
              }),
              stderr: "",
            };
          }
          if (argv.includes("related")) {
            assert(argv.includes(testScope));
            return {
              code: 0,
              stdout: JSON.stringify({ memories: [] }),
              stderr: "",
            };
          }
          if (argv.includes("config")) {
            return {
              code: 0,
              stdout: JSON.stringify(learningConfig()),
              stderr: "",
            };
          }
          if (argv.includes("l1-prepare")) {
            const ready = calls.filter((c) =>
              c.argv.includes("l1-prepare")
            ).length === 1;
            return {
              code: 0,
              stderr: "",
              stdout: JSON.stringify(
                ready
                  ? {
                    status: "prepared",
                    session_id: expectedEvidenceId,
                    lease_token: "fixture-lease",
                    scope: testScope,
                    user_text: preview!.userText,
                    verified_sender: TEST_READERS[0],
                    completed_at_ms: 200,
                    session_key: "agent:main:fixture",
                  }
                  : { status: "idle" },
              ),
            };
          }
          if (argv.includes("l1-apply")) {
            return {
              code: 0,
              stdout: JSON.stringify({ status: "committed", distilled: 1 }),
              stderr: "",
            };
          }
          if (argv.includes("record-runtime")) {
            return {
              code: 0,
              stdout: JSON.stringify({ event_id: METRIC_REQUEST_ID }),
              stderr: "",
            };
          }
          throw new Error(`unexpected command ${argv.join(" ")}`);
        },
      },
      agent: {
        runEmbeddedAgent(params: Record<string, unknown>) {
          modelCalls += 1;
          assert(
            String(params.prompt).includes(
              `Verified source speaker: ${TEST_READERS[0]}`,
            ),
          );
          assertEquals(params.provider, "vllm");
          assertEquals(params.model, "qwen3.8-27b-uncensored-fp8");
          assertEquals(params.thinkLevel, "high");
          assertEquals(params.reasoningLevel, "off");
          assert(params.workspaceDir !== "/tmp/task-workspace");
          assertEquals(params.timeoutMs, 120_000);
          assertEquals(params.sessionPersistence, "detached");
          assert(!("sessionFile" in params));
          return {
            payloads: [{
              text: JSON.stringify({
                eligible: true,
                memories: [{
                  canonical_key: "user:preference:response-style",
                  kind: "preference",
                  title: "Response style",
                  content: "The user prefers concise answers.",
                  evidence_quote: "I prefer concise answers.",
                  importance: 0.8,
                  confidence: 0.95,
                  supersedes_document_id: null,
                }],
              }),
            }],
          };
        },
      },
    },
  };
  const engine = __moonTest.createMoonContextEngine(api);
  const committed = await engine.commitTurn({
    ...acceptedParams([user, assistant]),
    runtimeContext: { cwd: "/tmp/task-workspace" },
  });
  assertEquals(committed, { status: "committed" });
  assert(!("afterTurn" in engine));
  assertEquals(modelCalls, 0);
  assertEquals(calls.length, 1);
  assert(calls[0].argv.includes("--queue-l1"));
  await __moonTest.createLearningScheduler(api, undefined, {
    l1: true,
    l2: false,
  }).tick();
  assertEquals(modelCalls, 1);
  assertEquals(calls.length, 7);
  assert(calls[0].argv.includes("record"));
  assert(calls[0].argv.includes("--admission-key"));
  assert(!calls[0].argv.includes("--audience-json"));
  assert(!calls[0].argv.includes("--sender"));
  assertEquals(
    calls[0].input,
    "User:\nI prefer concise answers.",
  );
  assert(!calls[0].argv.includes("I prefer concise answers."));
  assert(calls[1].argv.includes("config"));
  assert(calls[4].argv.includes("l1-apply"));
  assert(!calls[4].argv.includes("--proposal-json"));
  assert(!calls[4].argv.includes("The user prefers concise answers."));
  const proposal = JSON.parse(calls[4].input ?? "")[0];
  assertEquals(proposal.evidence_quote, "I prefer concise answers.");
  assert(calls[5].argv.includes("record-runtime"));
  assert(calls[5].argv.includes("--evidence-changed"));
  assert(calls[5].argv.includes("--learning-eligible"));
  assert(calls[5].argv.includes("--proposed-memories"));
});

Deno.test("L1 saves an entire turn or leaves its evidence for L2", async () => {
  const words = "Green bears Topaz. Blue has no cover label.";
  const params = acceptedParams([{
    role: "user",
    content: words,
    timestamp: 100,
  }, { role: "assistant", content: "OK.", timestamp: 200 }]);
  const id = __moonTest.acceptedTurnFromParams(params)!.evidenceSessionId;
  const base = {
    canonical_key: "green:label",
    content: "Topaz labels the green notebook.",
    evidence_quote: "Green bears Topaz.",
    kind: "fact",
    confidence: 0.99,
    importance: 0.9,
  };
  const other = {
    ...base,
    canonical_key: "blue:label",
    content: "The blue notebook is blank.",
    evidence_quote: "Blue has no cover label.",
    supersedes_document_id: 42,
  };
  for (
    const test of [
      { proposals: [base, other], stored: 2 },
      {
        proposals: [base, { ...other, evidence_quote: "Made up evidence." }],
        stored: 0,
      },
      {
        proposals: [base, { ...other, supersedes_document_id: "42" }],
        stored: 0,
      },
      { proposals: [base, { ...other, durability: "forever" }], stored: 0 },
      {
        proposals: [base, other, { ...base, canonical_key: "extra:key" }],
        stored: 0,
      },
    ]
  ) {
    let distilled = 0;
    let modelRuns = 0;
    let prepared = false;
    let recorded = false;
    const api = createApi({ code: 0, stdout: "", stderr: "" }, [], {
      learningMaxMemories: 2,
    }, () => {
      modelRuns++;
      return {
        payloads: [{
          text: JSON.stringify({ eligible: true, memories: test.proposals }),
        }],
      };
    });
    api.runtime.system.runCommandWithTimeout = (argv, options) => {
      let value: unknown;
      if (argv.includes("audience")) return testAudience;
      if (argv.includes("record")) {
        recorded = true;
        value = { session_id: id, scope: testScope, changed: true };
      } else if (argv.includes("reply-history")) value = { received: true };
      else if (argv.includes("related")) {
        value = {
          memories: [{
            document_id: 42,
            canonical_key: "blue:label",
            kind: "fact",
            content: "Blue is Topaz.",
            last_confirmed_at_ms: 99,
          }],
        };
      } else if (argv.includes("config")) value = learningConfig();
      else if (argv.includes("l1-prepare")) {
        value = prepared ? { status: "idle" } : {
          status: "prepared",
          session_id: id,
          lease_token: "fixture-lease",
          scope: testScope,
          user_text: words,
          completed_at_ms: 200,
          verified_sender: TEST_READERS[0],
          session_key: "agent:main:fixture",
        };
        prepared = true;
      } else if (argv.includes("l1-apply")) {
        distilled = JSON.parse(options.input ?? "[]").length;
        value = { status: "committed", distilled };
      } else if (argv.includes("record-runtime")) {
        value = { event_id: METRIC_REQUEST_ID };
      } else throw new Error("unexpected command");
      return { code: 0, stdout: JSON.stringify(value), stderr: "" };
    };
    assertEquals(
      await __moonTest.createMoonContextEngine(api).commitTurn(params),
      { status: "committed" },
    );
    assertEquals(modelRuns, 0);
    await __moonTest.createLearningScheduler(api, undefined, {
      l1: true,
      l2: false,
    }).tick();
    assertEquals([recorded, modelRuns, distilled], [true, 1, test.stored]);
  }
});

Deno.test("adapter omits remote-provider arguments in lexical mode", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  const argv = __moonTest.candidateArguments(settings);
  assert(!argv.includes("--provider"));
  assert(!argv.includes("--api-key-env"));
});

Deno.test("hybrid mode uses the private local stdio worker", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
    { mode: "hybrid" },
  ));
  assertEquals(
    __moonTest.stdioWorkerArguments(settings),
    [
      "/tmp/bin/moon",
      "--home",
      "/tmp/moon-home",
      "--database",
      "/tmp/moon-home/state/moon.sqlite",
      "--dimensions",
      "384",
      "serve",
      "--provider",
      "local",
    ],
  );
});

Deno.test("adapter commands pin every explicit home to its own database", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
    { moonHome: "/tmp/moon isolated home/", mode: "hybrid" },
  ));
  const turn = {
    evidenceSessionId: "isolated-turn",
    completedAtMs: 100,
    metadata: {},
  };
  for (
    const argv of [
      __moonTest.candidateArguments(settings),
      __moonTest.stdioWorkerArguments(settings),
      __moonTest.recordArguments(settings, turn, "a".repeat(64)),
      __moonTest.metricInjectionArguments(settings, METRIC_REQUEST_ID, true),
      __moonTest.runtimeMetricArguments(settings, {
        event_kind: "learning",
        status: "ok",
        duration_us: 0,
      }),
    ]
  ) {
    const databaseFlag = argv.indexOf("--database");
    assert(databaseFlag > 0, "explicit --home must override MOON_DATABASE");
    assertEquals(
      argv[databaseFlag + 1],
      "/tmp/moon isolated home/state/moon.sqlite",
    );
  }
  const implicit = { ...settings, moonHome: null };
  assert(
    !__moonTest.candidateArguments(implicit).includes("--database"),
  );
  assert(!__moonTest.stdioWorkerArguments(implicit).includes("--database"));
});

function fakeMoonWorker() {
  const written: string[] = [];
  return Object.assign(new EventEmitter(), {
    stdout: Object.assign(new EventEmitter(), { setEncoding() {} }),
    stdin: Object.assign(new EventEmitter(), {
      write(value: string) {
        written.push(value);
        return true;
      },
    }),
    written,
    killed: false,
    killCount: 0,
    kill() {
      this.killed = true;
      this.killCount += 1;
      return true;
    },
  });
}

function fakeMoonSpawner(children: ReturnType<typeof fakeMoonWorker>[]) {
  // The injected child implements only the stdio/process events used by Moon.
  return (() => {
    const child = fakeMoonWorker();
    children.push(child);
    return child;
  }) as unknown as typeof spawn;
}

Deno.test("worker timeout recovery ignores retired output errors and exit", async () => {
  const children: ReturnType<typeof fakeMoonWorker>[] = [];
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  const client = new __moonTest.MoonStdioClient(
    settings,
    fakeMoonSpawner(children),
  );
  const timedOut = await client.request({ op: "context" }, 1).catch(
    (error: Error) => error.message,
  );
  assertEquals(timedOut, "moon worker request timed out after 1ms");
  const retired = children[0];
  const replacement = client.request({ op: "context" }, 1_000);
  const active = children[1];
  const { id } = JSON.parse(active.written[0]);
  active.stdout.emit("data", `{"id":${id},"ok":true,"result":`);
  retired.stdout.emit("data", "invalid retired output\n");
  retired.emit("error", new Error("retired process error"));
  retired.stdout.emit("error", new Error("retired stdout error"));
  retired.stdin.emit("error", new Error("retired stdin error"));
  retired.emit("exit", null, "SIGTERM");
  retired.emit("close", null, "SIGTERM");
  active.stdout.emit("data", '"recovered"}\n');
  assertEquals(await replacement, "recovered");
  assertEquals(active.killCount, 0);
  assert(Object.is(client.child, active));
  assertEquals(retired.killCount, 1);
  const disposed = client.dispose();
  active.emit("exit", null, "SIGTERM");
  active.emit("close", null, "SIGTERM");
  await disposed;
});

Deno.test("worker disposal waits for retiring children and is idempotent", async () => {
  const children: ReturnType<typeof fakeMoonWorker>[] = [];
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  const client = new __moonTest.MoonStdioClient(
    settings,
    fakeMoonSpawner(children),
  );
  const timedOut = client.request({ op: "context" }, 1).catch(() => {});
  await timedOut;
  const replacement = client.request({ op: "context" }, 1_000).catch(
    (error: Error) => error.message,
  );
  let disposed = false;
  const first = client.dispose().then(() => {
    disposed = true;
  });
  const repeated = client.dispose();
  assertEquals(await replacement, "moon worker disposed");
  assertEquals(children.map((child) => child.killCount), [1, 1]);
  children[1].emit("close", null, "SIGTERM");
  await Promise.resolve();
  assertEquals(disposed, false);
  children[0].emit("close", null, "SIGTERM");
  await Promise.all([first, repeated]);
  assertEquals(disposed, true);
  assertEquals(client.pending.size, 0);
  assertEquals(client.childClosures.size, 0);
  await client.dispose();
  assertEquals(children.map((child) => child.killCount), [1, 1]);
});

Deno.test("worker pipe failures reject pending work and clear request timers", async () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  for (const failure of ["write", "stdin", "stdout"] as const) {
    const children: ReturnType<typeof fakeMoonWorker>[] = [];
    const client = new __moonTest.MoonStdioClient(
      settings,
      fakeMoonSpawner(children),
    );
    client.start();
    const child = children[0];
    if (failure === "write") {
      child.stdin.write = () => {
        throw new Error("pipe failed");
      };
    }
    const request = client.request({ op: "context" }, 1_000).catch(
      (error: Error) => error.message,
    );
    if (failure !== "write") {
      child[failure].emit(
        "error",
        new Error("pipe failed"),
      );
    }
    assertEquals(await request, "pipe failed");
    assertEquals(client.pending.size, 0);
    assertEquals(client.child, null);
    assertEquals(child.killCount, 1);
    const disposed = client.dispose();
    child.emit("close", null, "SIGTERM");
    await disposed;
  }
});

Deno.test("plugin manifest is a strict context-engine manifest", async () => {
  const manifest = JSON.parse(
    await Deno.readTextFile(
      new URL("./openclaw.plugin.json", import.meta.url),
    ),
  );
  assertEquals(manifest.id, "moon");
  assertEquals(manifest.kind, "context-engine");
  assertEquals(manifest.contracts.tools, [
    "moon_source_learn",
    "moon_topic_compile",
    "moon_search",
    "moon_read",
    "moon_links",
    "moon_browse",
    "moon_write",
    "moon_private_search",
    "moon_private_read",
  ]);
  assertEquals(manifest.toolMetadata.moon_write, {
    optional: true,
    sideEffecting: true,
  });
  assertEquals(manifest.toolMetadata.moon_source_learn.optional, true);
  assertEquals(manifest.toolMetadata.moon_topic_compile.optional, true);
  assertEquals(manifest.configSchema.additionalProperties, false);
  assert(!("apiKeyEnv" in manifest.configSchema.properties));
  assert(!("endpoint" in manifest.configSchema.properties));
  assert(
    !Object.keys(manifest.configSchema.properties).some((key) =>
      key.toLowerCase().includes("codex")
    ),
  );
});

Deno.test("plugin registers the context engine and local compaction provider", async () => {
  const services: Record<string, unknown>[] = [];
  const engineFactories: Array<() => unknown> = [];
  const compactionProviders: Record<string, unknown>[] = [];
  moonPlugin.register({
    config: { plugins: { slots: { contextEngine: "moon" } } },
    registerService(value: Record<string, unknown>) {
      services.push(value);
    },
    registerContextEngine(_id: string, factory: () => unknown) {
      engineFactories.push(factory);
    },
    registerCompactionProvider(provider: Record<string, unknown>) {
      compactionProviders.push(provider);
    },
  });
  const service = services[0];
  assertEquals(service.id, "moon-local-embedding-worker");
  assert(typeof service.start === "function");
  assert(typeof service.stop === "function");
  assert(typeof engineFactories[0] === "function");
  assertEquals(compactionProviders[0]?.id, "moon-local");
  assert(typeof compactionProviders[0]?.summarize === "function");
  await (service.stop as () => Promise<void>)();
});

async function beforeServiceStopDeadline<T>(promise: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_, reject) => {
        // Leave margin inside OpenClaw's five-second replacement deadline.
        timer = setTimeout(
          () => reject(new Error("service did not settle")),
          4000,
        );
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

Deno.test("service shutdown interrupts L2 embedding and restart owns a fresh worker", async () => {
  const prototype = __moonTest.MoonStdioClient.prototype;
  const originalRequest = prototype.request;
  const originalDispose = prototype.dispose;
  const workers: object[] = [];
  const blocked = new Map<object, (error: Error) => void>();
  let embeddingEntered = Promise.withResolvers<void>();
  let configs = 0;
  const api = createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
    { embeddingEnabled: true },
    () => ({ payloads: [{ text: '{"actions":[]}' }] }),
  );
  api.runtime.system.runCommandWithTimeout = (argv) => {
    let output;
    if (argv.includes("config")) {
      configs += 1;
      output = learningConfig({}, {
        enabled: true,
        fallback_enabled: false,
        max_batches_per_day: configs,
      });
    } else if (argv.includes("prepare")) {
      const key = argv[argv.indexOf("--run-key") + 1];
      output = configs > 1 && key.endsWith(":0") ? { status: "committed" } : {
        status: "prepared",
        run_id: `run-${configs}`,
        scope: "global",
        evidence: [],
        memories: [],
      };
    } else if (argv.includes("apply")) {
      output = { status: "committed", action_count: 0, processed_evidence: 0 };
    } else throw new Error("unexpected command");
    return { code: 0, stdout: JSON.stringify(output), stderr: "" };
  };
  const services: Array<{ start(): void; stop(): Promise<void> }> = [];
  moonPlugin.register({
    ...api,
    config: { ...api.config, plugins: { slots: { contextEngine: "moon" } } },
    registerService(service: typeof services[number]) {
      services.push(service);
    },
    registerContextEngine() {},
    registerCompactionProvider() {},
  });
  const service = services[0];
  prototype.request = function (
    this: typeof prototype,
    operation: { op: string },
  ) {
    assertEquals(operation.op, "embed");
    workers.push(this);
    embeddingEntered.resolve();
    return new Promise((_, reject) => blocked.set(this, reject));
  };
  prototype.dispose = function (this: typeof prototype) {
    blocked.get(this)?.(new Error("fixture worker disposed"));
    blocked.delete(this);
    return originalDispose.call(this);
  };
  try {
    service.start();
    await beforeServiceStopDeadline(embeddingEntered.promise);
    await beforeServiceStopDeadline(service.stop());
    assertEquals(blocked.size, 0);

    embeddingEntered = Promise.withResolvers<void>();
    service.start();
    await beforeServiceStopDeadline(embeddingEntered.promise);
    assertEquals(workers.length, 2);
    assert(workers[0] !== workers[1]);
    await beforeServiceStopDeadline(service.stop());
    assertEquals(blocked.size, 0);
  } finally {
    for (const release of blocked.values()) {
      release(new Error("fixture cleanup"));
    }
    blocked.clear();
    await service.stop();
    prototype.request = originalRequest;
    prototype.dispose = originalDispose;
  }
});

Deno.test("scheduler shutdown aborts pending config, prepare and apply commands", async () => {
  for (const phase of ["config", "prepare", "apply"]) {
    const entered = Promise.withResolvers<void>();
    const blocked = Promise.withResolvers<
      { code: number; stdout: string; stderr: string }
    >();
    let cancelled = false;
    let cleanupTimeout: number | undefined;
    const logs: string[] = [];
    const api = createApi(
      { code: 0, stdout: "", stderr: "" },
      [],
      {},
      () => ({ payloads: [{ text: '{"actions":[]}' }] }),
    );
    api.logger.error = (...messages: unknown[]) => {
      logs.push(messages.map(String).join(" "));
    };
    api.runtime.system.runCommandWithTimeout = (argv, options) => {
      if (argv.includes(phase)) {
        assert(options.signal instanceof AbortSignal);
        options.signal.addEventListener("abort", () => {
          cancelled = true;
          blocked.reject(new Error("fixture command cancelled"));
        }, { once: true });
        entered.resolve();
        return blocked.promise;
      }
      const output = argv.includes("config")
        ? learningConfig({}, { enabled: true, fallback_enabled: false })
        : argv.includes("prepare")
        ? {
          status: "prepared",
          run_id: "run",
          scope: "global",
          evidence: [],
          memories: [],
        }
        : { status: "failed" };
      if (argv.includes("fail")) {
        cleanupTimeout = options.timeoutMs;
        assert(options.signal === undefined);
      }
      return { code: 0, stdout: JSON.stringify(output), stderr: "" };
    };
    const scheduler = __moonTest.createLearningScheduler(api);
    const running = scheduler.tick();
    try {
      await beforeServiceStopDeadline(entered.promise);
      await beforeServiceStopDeadline(scheduler.stop());
      assert(cancelled);
      assertEquals(logs, [
        `moon synthesis degraded phase=${phase} code=command_cancelled; inspect moon config validate and moon learning status`,
      ]);
      if (phase === "apply") assertEquals(cleanupTimeout, 1000);
    } finally {
      blocked.reject(new Error("fixture cleanup"));
      await scheduler.stop();
      await running;
    }
  }
});

Deno.test("late L2 apply completion cannot create an embedding worker after service stop", async () => {
  const entered = Promise.withResolvers<void>();
  const completed = Promise.withResolvers<
    { code: number; stdout: string; stderr: string }
  >();
  const prototype = __moonTest.MoonStdioClient.prototype;
  const originalRequest = prototype.request;
  let embeddingRequests = 0;
  const api = createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
    { embeddingEnabled: true },
    () => ({ payloads: [{ text: '{"actions":[]}' }] }),
  );
  api.runtime.system.runCommandWithTimeout = (argv) => {
    if (argv.includes("apply")) {
      entered.resolve();
      // Model a command that committed just as cancellation was requested.
      return completed.promise;
    }
    const output = argv.includes("config")
      ? learningConfig({}, {
        enabled: true,
        fallback_enabled: false,
        max_batches_per_day: 1,
      })
      : {
        status: "prepared",
        run_id: "run",
        scope: "global",
        evidence: [],
        memories: [],
      };
    return { code: 0, stdout: JSON.stringify(output), stderr: "" };
  };
  const services: Array<{ start(): void; stop(): Promise<void> }> = [];
  moonPlugin.register({
    ...api,
    config: { ...api.config, plugins: { slots: { contextEngine: "moon" } } },
    registerService(service: typeof services[number]) {
      services.push(service);
    },
    registerContextEngine() {},
    registerCompactionProvider() {},
  });
  prototype.request = () => {
    embeddingRequests += 1;
    return Promise.resolve({ embedded: 0, remaining: 0 });
  };
  try {
    services[0].start();
    await beforeServiceStopDeadline(entered.promise);
    const stopping = services[0].stop();
    completed.resolve({
      code: 0,
      stdout: JSON.stringify({
        status: "committed",
        action_count: 0,
        processed_evidence: 0,
      }),
      stderr: "",
    });
    await beforeServiceStopDeadline(stopping);
    assertEquals(embeddingRequests, 0);
  } finally {
    completed.resolve({ code: 1, stdout: "", stderr: "fixture cleanup" });
    await services[0].stop();
    prototype.request = originalRequest;
  }
});

Deno.test("model routing uses the OpenClaw primary model", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const embeddedCalls: Record<string, unknown>[] = [];
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    calls,
    {},
    (params) => {
      embeddedCalls.push(params);
      return { payloads: [{ text: "READY" }] };
    },
  );
  const settings = __moonTest.resolveSettings(api);
  const result = await __moonTest.runModelWithFallback(
    api,
    settings,
    "Return READY.",
    { sessionFile: "/tmp/moon-test-session.jsonl" },
  );
  assertEquals(result.modelRoute, "primary");
  assertEquals(result.reasoning, "off");
  assertEquals(result.output, "READY");
  assertEquals(embeddedCalls[0]?.provider, "vllm");
  assertEquals(embeddedCalls[0]?.model, "local-primary");
  assertEquals(embeddedCalls[0]?.thinkLevel, "off");
  assertEquals(embeddedCalls[0]?.reasoningLevel, "off");
  assertEquals(embeddedCalls[0]?.modelFallbacksOverride, []);
  assertEquals(embeddedCalls[0]?.modelRun, true);
  assertEquals(embeddedCalls[0]?.promptMode, "none");
  assertEquals(embeddedCalls[0]?.disableTools, true);
  assertEquals(embeddedCalls[0]?.sessionPersistence, "detached");
  assert(!("sessionFile" in embeddedCalls[0]));
  assertEquals(embeddedCalls[0]?.timeoutMs, 120_000);
  assertEquals(calls.length, 0);
});

Deno.test("model routing uses a provider-neutral fallback", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const baseApi = createApi(
    { code: 1, stdout: "", stderr: "" },
    calls,
    { fallbackReasoning: "ultra" },
  );
  const modelCalls: Array<Record<string, unknown>> = [];
  const api = {
    ...baseApi,
    runtime: {
      ...baseApi.runtime,
      agent: {
        runEmbeddedAgent(params: Record<string, unknown>) {
          modelCalls.push(params);
          if (params.provider === "vllm") {
            throw new Error("primary unavailable");
          }
          return { payloads: [{ text: "READY" }] };
        },
      },
    },
  };
  const settings = __moonTest.resolveSettings(api);
  const result = await __moonTest.runModelWithFallback(
    api,
    settings,
    "private canary prompt",
    { sessionFile: "/tmp/moon-test-session.jsonl" },
  );
  assertEquals(result.modelRoute, "fallback");
  assertEquals(result.model, "openai/remote-fallback");
  assertEquals(modelCalls.map((call) => `${call.provider}/${call.model}`), [
    "vllm/local-primary",
    "openai/remote-fallback",
  ]);
  assertEquals(modelCalls.map((call) => call.thinkLevel), ["off", "ultra"]);
  assertEquals(modelCalls.map((call) => call.reasoningLevel), ["off", "off"]);
  assertEquals(calls.length, 0);
});

Deno.test("model attempts use detached identities without a file-backed transcript target", async () => {
  const sessionIds: string[] = [];
  const sessionKeys: string[] = [];
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    [],
    {},
    (params) => {
      assertEquals(params.sessionPersistence, "detached");
      assert(!("sessionFile" in params));
      sessionIds.push(String(params.sessionId));
      sessionKeys.push(String(params.sessionKey));
      if (params.provider === "vllm") {
        throw new Error("primary unavailable");
      }
      return { payloads: [{ text: "READY" }] };
    },
  );
  await __moonTest.runModelWithFallback(
    api,
    __moonTest.resolveSettings(api),
    "Return READY.",
    {
      sessionFile: "/tmp/live-transcript-must-not-be-used.jsonl",
      sessionId: "live-session",
      sessionKey: "agent:research:discord:channel:123",
    },
  );
  assertEquals(new Set(sessionIds).size, 2);
  assert(!sessionIds.includes("live-session"));
  assertEquals(new Set(sessionKeys).size, 2);
  assert(
    sessionKeys.every((key) =>
      /^agent:research:internal-session-effects:incognito-[^:]+$/.test(key)
    ),
  );
});

Deno.test("model routing accepts only final answer payloads", async () => {
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    [],
    {},
    () => ({
      payloads: [
        { text: "private reasoning", isReasoning: true },
        { text: "working on it", isCommentary: true },
        { text: '{"eligible":false}' },
      ],
    }),
  );
  const result = await __moonTest.runModelWithFallback(
    api,
    __moonTest.resolveSettings(api),
    "Return JSON.",
    { validateOutput: JSON.parse },
  );
  assertEquals(result.output, '{"eligible":false}');
  assertEquals(result.validatedOutput, { eligible: false });
});

Deno.test("model helpers use native ephemeral identities with the correct agent owner", async () => {
  const cases = [
    {
      agents: {
        entries: { research: {}, system: {} },
        defaults: { systemAgent: { agentId: "system" } },
      },
      params: {
        sessionKey: "agent:research:discord:channel:123",
        agentId: "research",
      },
      owner: "research",
    },
    {
      agents: { entries: { research: {}, system: {} } },
      params: { agentId: "research" },
      owner: "research",
    },
    {
      agents: {
        entries: { research: {}, system: {} },
        defaults: { systemAgent: { agentId: "system" } },
      },
      params: {},
      owner: "system",
    },
    { agents: { entries: { research: {} } }, params: {}, owner: "research" },
    { agents: { list: [{ id: "research" }] }, params: {}, owner: "research" },
    {
      agents: { entries: { research: { default: true }, system: {} } },
      params: {},
      owner: "research",
    },
    {
      agents: { list: [{ id: "research", default: true }, { id: "system" }] },
      params: {},
      owner: "research",
    },
    { agents: { defaults: {} }, params: {}, owner: "main" },
  ];
  for (const example of cases) {
    const runs: Array<Record<string, unknown>> = [];
    const api = createApi(
      { code: 1, stdout: "", stderr: "unexpected command" },
      [],
      {},
      (params) => {
        runs.push(params);
        return { payloads: [{ text: "READY" }] };
      },
    );
    Object.assign(api.config, { agents: example.agents });
    await __moonTest.runOpenClawModel(
      api,
      __moonTest.resolveSettings(api),
      "Return READY",
      {
        ...example.params,
        modelRef: "openai/gpt-6-astra",
        reasoning: "low",
        route: "primary",
      },
    );
    const run = runs[0];
    assertEquals(run.agentId, example.owner);
    const key = String(run.sessionKey);
    assert(
      /^agent:[a-z0-9][a-z0-9_-]{0,63}:internal-session-effects:incognito-[^:]+$/
        .test(key),
    );
    assert(
      key.startsWith(
        `agent:${example.owner}:internal-session-effects:incognito-`,
      ),
    );
    const suffix = key.split(":incognito-")[1];
    assertEquals(run.sessionId, `internal-session-effects-${suffix}`);
    assertEquals(run.sessionPersistence, "detached");
    assertEquals(run.toolsAllow, []);
    assertEquals(run.disableTools, true);
    assertEquals(run.disableMessageTool, true);
    assert(run.config === api.config);
  }
});

Deno.test("model helpers reject ambiguous and conflicting agent owners before inference", async () => {
  const cases = [
    {
      agents: {},
      params: { sessionKey: "agent:research:discord:123", agentId: "other" },
    },
    { agents: {}, params: { sessionKey: "agent::discord:123" } },
    { agents: {}, params: { agentId: "bad:owner" } },
    { agents: { entries: {} }, params: {} },
    { agents: { list: [] }, params: {} },
    { agents: { entries: { first: {}, second: {} } }, params: {} },
    {
      agents: {
        ownership: "explicit",
        entries: { first: { default: true }, second: {} },
      },
      params: {},
    },
    {
      agents: {
        entries: { first: {} },
        defaults: { systemAgent: { agentId: "" } },
      },
      params: {},
    },
  ];
  for (const example of cases) {
    let runs = 0;
    const api = createApi(
      { code: 1, stdout: "", stderr: "unexpected command" },
      [],
      {},
      () => {
        runs += 1;
        return { payloads: [{ text: "READY" }] };
      },
    );
    Object.assign(api.config, { agents: example.agents });
    let rejected = false;
    try {
      await __moonTest.runOpenClawModel(
        api,
        __moonTest.resolveSettings(api),
        "Return READY",
        {
          ...example.params,
          modelRef: "openai/gpt-6-astra",
          reasoning: "low",
          route: "primary",
        },
      );
    } catch {
      rejected = true;
    }
    assert(rejected);
    assertEquals(runs, 0);
  }
});

Deno.test("model routing honours cancellation before starting inference", async () => {
  let calls = 0;
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    [],
    {},
    () => {
      calls += 1;
      return { payloads: [{ text: "READY" }] };
    },
  );
  const controller = new AbortController();
  controller.abort(new Error("private cancellation details"));
  let message = "";
  try {
    await __moonTest.runModelWithFallback(
      api,
      __moonTest.resolveSettings(api),
      "Return READY.",
      { signal: controller.signal },
    );
  } catch (error) {
    message = String(error);
  }
  assertEquals(calls, 0);
  assert(message.includes("model request cancelled"));
  assert(!message.includes("private cancellation details"));
});

Deno.test("cancelling an active model request stops fallback routing", async () => {
  const controller = new AbortController();
  let calls = 0;
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    [],
    {},
    (params) => {
      calls += 1;
      assert(params.abortSignal === controller.signal);
      assertEquals(params.timeoutMs, 4_000);
      controller.abort();
      return { payloads: [{ text: "partial response" }] };
    },
  );
  let message = "";
  try {
    await __moonTest.runModelWithFallback(
      api,
      __moonTest.resolveSettings(api),
      "Return READY.",
      { signal: controller.signal, timeoutMs: 4_000 },
    );
  } catch (error) {
    message = String(error);
  }
  assertEquals(calls, 1);
  assert(message.includes("model request cancelled"));
});

Deno.test("runtime abort metadata rejects partial output without a fallback", async () => {
  let calls = 0;
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    [],
    {},
    () => {
      calls += 1;
      return {
        payloads: [{ text: "partial response" }],
        meta: { aborted: true },
      };
    },
  );
  let message = "";
  try {
    await __moonTest.runModelWithFallback(
      api,
      __moonTest.resolveSettings(api),
      "Return READY.",
    );
  } catch (error) {
    message = String(error);
  }
  assertEquals(calls, 1);
  assert(message.includes("model request cancelled"));
});

Deno.test("runtime error metadata rejects partial output and allows model fallback", async () => {
  const calls: string[] = [];
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    [],
    {},
    (params) => {
      calls.push(String(params.provider));
      return params.provider === "vllm"
        ? {
          payloads: [{ text: "partial response" }],
          meta: {
            error: { kind: "incomplete_turn", message: "private details" },
          },
        }
        : { payloads: [{ text: "READY" }] };
    },
  );
  const outcome = await __moonTest.runModelWithFallback(
    api,
    __moonTest.resolveSettings(api),
    "Return READY.",
  );
  assertEquals(calls, ["vllm", "openai"]);
  assertEquals(outcome.output, "READY");
  assertEquals(outcome.modelRoute, "fallback");
});

Deno.test("runtime timeout metadata allows fallback without accepting partial output", async () => {
  const calls: string[] = [];
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    [],
    {},
    (params) => {
      calls.push(String(params.provider));
      return params.provider === "vllm"
        ? {
          payloads: [{ text: "partial response" }],
          meta: { aborted: true, timeoutPhase: "provider" },
        }
        : { payloads: [{ text: "READY" }] };
    },
  );
  const outcome = await __moonTest.runModelWithFallback(
    api,
    __moonTest.resolveSettings(api),
    "Return READY.",
  );
  assertEquals(calls, ["vllm", "openai"]);
  assertEquals(outcome.output, "READY");
  assertEquals(outcome.modelRoute, "fallback");
});

Deno.test("local compaction uses an isolated reasoning-off model run", async () => {
  const embeddedCalls: Record<string, unknown>[] = [];
  const api = createApi(
    { code: 1, stdout: "", stderr: "should not run" },
    [],
    {
      compactionModel: "vllm/local-compactor",
      compactionReasoning: "off",
      compactionMaxTokens: 2048,
    },
    (params) => {
      embeddedCalls.push(params);
      return { payloads: [{ text: "## Goal\nContinue local work safely." }] };
    },
  );
  const output = await __moonTest.summarizeCompaction(api, {
    messages: [{
      role: "assistant",
      content: [{ type: "toolCall", id: "call_123", name: "exec" }],
    }, {
      role: "toolResult",
      toolCallId: "call_123",
      content: [{ type: "text", text: "completed" }],
    }],
    previousSummary: "Earlier work used only local models.",
    customInstructions: "Preserve opaque identifiers exactly.",
    compressionRatio: 0.25,
  });
  assertEquals(output, "## Goal\nContinue local work safely.");
  assertEquals(embeddedCalls.length, 1);
  assertEquals(embeddedCalls[0]?.provider, "vllm");
  assertEquals(embeddedCalls[0]?.model, "local-compactor");
  assertEquals(embeddedCalls[0]?.thinkLevel, "off");
  assertEquals(embeddedCalls[0]?.reasoningLevel, "off");
  assertEquals(embeddedCalls[0]?.modelFallbacksOverride, []);
  assertEquals(embeddedCalls[0]?.streamParams, { maxTokens: 2048 });
  assertEquals(embeddedCalls[0]?.modelRun, true);
  assertEquals(embeddedCalls[0]?.promptMode, "none");
  assert(String(embeddedCalls[0]?.prompt).includes("call_123"));
  assert(
    String(embeddedCalls[0]?.prompt).includes(
      "Preserve opaque identifiers exactly.",
    ),
  );
  assert(
    String(embeddedCalls[0]?.prompt).includes(
      "Earlier work used only local models.",
    ),
  );
  assertEquals(embeddedCalls[0]?.sessionPersistence, "detached");
  assert(!("sessionFile" in embeddedCalls[0]));
});

Deno.test("local compaction redacts provider failure details", async () => {
  const api = createApi(
    { code: 1, stdout: "", stderr: "" },
    [],
    { compactionModel: "vllm/local-compactor" },
    () => {
      throw new Error("private transcript and TOKEN=must-not-leak");
    },
  );
  let message = "";
  try {
    await __moonTest.summarizeCompaction(api, { messages: [] });
  } catch (error) {
    message = String(error);
  }
  assert(message.includes("Moon local compaction model request failed"));
  assert(!message.includes("must-not-leak"));
  assert(!message.includes("private transcript"));
});

Deno.test("local compaction follows host identifier-preservation policy", () => {
  const custom = __moonTest.compactionPrompt({
    messages: [],
    summarizationInstructions: {
      identifierPolicy: "custom",
      identifierInstructions: "Keep only ticket identifiers exactly.",
    },
  });
  assert(custom.includes("Keep only ticket identifiers exactly."));
  assert(!custom.includes("Preserve exact opaque identifiers"));
  const off = __moonTest.compactionPrompt({
    messages: [],
    summarizationInstructions: { identifierPolicy: "off" },
  });
  assert(!off.includes("Preserve exact opaque identifiers"));
  const strict = __moonTest.compactionPrompt({ messages: [] });
  assert(strict.includes("Preserve exact opaque identifiers"));
});

Deno.test("local compaction rejects an OpenClaw error payload", async () => {
  const api = createApi(
    { code: 1, stdout: "", stderr: "" },
    [],
    { compactionModel: "vllm/local-compactor" },
    () => ({
      payloads: [{
        text: "⚠️ Agent couldn't generate a response. Please try again.",
        isError: true,
      }],
    }),
  );
  let message = "";
  try {
    await __moonTest.summarizeCompaction(api, { messages: [] });
  } catch (error) {
    message = String(error);
  }
  assert(message.includes("Moon local compaction model request failed"));
  assert(!message.includes("couldn't generate"));
});

Deno.test("model routing falls back when primary output fails validation", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const modelCalls: string[] = [];
  const api = createApi(
    { code: 1, stdout: "", stderr: "" },
    calls,
    {},
    (params) => {
      const modelRef = `${params.provider}/${params.model}`;
      modelCalls.push(modelRef);
      return {
        payloads: [{
          text: params.provider === "vllm" ? "not json" : '{"ok":true}',
        }],
      };
    },
  );
  const settings = __moonTest.resolveSettings(api);
  const result = await __moonTest.runModelWithFallback(
    api,
    settings,
    "Return JSON.",
    {
      sessionFile: "/tmp/moon-test-session.jsonl",
      validateOutput: JSON.parse,
    },
  );
  assertEquals(result.modelRoute, "fallback");
  assertEquals(result.validatedOutput, { ok: true });
  assertEquals(modelCalls, ["vllm/local-primary", "openai/remote-fallback"]);
});

Deno.test("model routing inherits OpenClaw primary and fallback models", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  assertEquals(settings.primaryModel, "vllm/local-primary");
  assertEquals(settings.fallbackModel, "openai/remote-fallback");
  assertEquals(settings.primaryReasoning, "off");
  assertEquals(settings.fallbackReasoning, "off");
  assertEquals(settings.compactionModel, "vllm/local-primary");
  assertEquals(settings.compactionReasoning, "off");
  assertEquals(settings.compactionTimeoutMs, 180_000);
  assertEquals(settings.compactionMaxTokens, 4_096);
});

Deno.test("plugin model routing overrides OpenClaw defaults", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
    {
      primaryModel: "anthropic/claude-sonnet",
      fallbackModel: "google/gemini-pro",
      primaryReasoning: "high",
      fallbackReasoning: "low",
    },
  ));
  assertEquals(settings.primaryModel, "anthropic/claude-sonnet");
  assertEquals(settings.fallbackModel, "google/gemini-pro");
  assertEquals(settings.primaryReasoning, "high");
  assertEquals(settings.fallbackReasoning, "low");
});

Deno.test("duplicate fallback models are ignored", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
    {
      primaryModel: "vllm/same-model",
      fallbackModel: "vllm/same-model",
    },
  ));
  assertEquals(settings.primaryModel, "vllm/same-model");
  assertEquals(settings.fallbackModel, null);
});

Deno.test("learning settings use a smaller packet", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  assertEquals(settings.maxChars, 3_500);
});

Deno.test("packet budgeting counts Unicode characters like Rust", () => {
  assertEquals(__moonTest.unicodeLength("Moon 🌙"), 6);
  assertEquals("Moon 🌙".length, 7);
});

Deno.test("learning evidence must support every numeric claim", () => {
  assert(__moonTest.evidenceSupportsContent(
    "Einstein was born on 14 March 1879 at 11:30 in Ulm.",
    "The birth certificate records 14 March 1879 at 11:30 in Ulm.",
  ));
  assert(
    !__moonTest.evidenceSupportsContent(
      "Einstein's Ascendant is Cancer 11°38′16″.",
      "The birth certificate records 14 March 1879 at 11:30 in Ulm.",
    ),
  );
});

Deno.test("learning numeric grounding compares complete values without precision loss", () => {
  for (
    const [claim, quote] of [
      ["100", "1000"],
      ["10", "10.5"],
      ["-100", "100"],
      ["100", "-100"],
      ["+100", "-100"],
      ["0.5", ".5"],
      ["5", ".5"],
      ["1", "1e3"],
      ["1e3", "1e30"],
      ["2026-09-07", "2026-09-07-01"],
      ["2026", "2026-09-07"],
      ["11:30", "11:30:59"],
      ["2.5", "2.5.3"],
      ["1/2", "1/20"],
      ["100", "1,000"],
      ["1000", "10,00"],
      ["1000", "1,0000"],
      ["1234567", "12,34,567"],
      ["1000", "1,000.00"],
      ["9007199254740992", "9007199254740993"],
      ["123456789012345678901", "1234567890123456789010"],
    ]
  ) {
    assert(
      !__moonTest.evidenceSupportsContent(
        `The recorded value is ${claim}.`,
        `The recorded value is ${quote}.`,
      ),
      `${JSON.stringify(claim)} must not be supported by ${
        JSON.stringify(quote)
      }`,
    );
  }
  for (
    const [claim, quote] of [
      ["100", "100"],
      ["-100", "-100"],
      ["+100", "+100"],
      ["-100", "−100"],
      [".5", ".5"],
      ["-.5", "−.5"],
      ["10.5", "10.5"],
      ["1e-3", "1E-3"],
      ["2026-09-07", "2026-09-07"],
      ["11:30:59", "11:30:59"],
      ["2.5.3", "2.5.3"],
      ["1/2", "1/2"],
      ["1000", "1,000"],
      ["1,000", "1000"],
      ["1000.50", "1,000.50"],
      ["-1000.50", "-1,000.50"],
      ["+1000", "+1,000"],
      ["1234567", "1,234,567"],
      ["123456789012345678901", "123456789012345678901"],
      ["123456789012345678901", "123,456,789,012,345,678,901"],
    ]
  ) {
    assert(
      __moonTest.evidenceSupportsContent(
        `The recorded value is ${claim}.`,
        `The recorded value is ${quote}.`,
      ),
      `${JSON.stringify(claim)} should be supported by ${
        JSON.stringify(quote)
      }`,
    );
  }
});

Deno.test("learning proposals reject a truncated amount and accept a complete grouped amount", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  const quote = "The budget is 1,000 dollars.";
  const raw = {
    canonical_key: "project:budget",
    kind: "fact",
    title: "Project budget",
    content: "The budget is 100 dollars.",
    evidence_quote: quote,
    importance: 0.9,
    confidence: 0.99,
    supersedes_document_id: null,
  };
  const turn = { userText: quote, transcript: `User:\n${quote}` };
  assertEquals(
    __moonTest.normalizeProposal(raw, turn, settings, []),
    null,
  );
  const valid = __moonTest.normalizeProposal(
    { ...raw, content: "The budget is 1000 dollars." },
    turn,
    settings,
    [],
  );
  assertEquals(valid?.content, "The budget is 1000 dollars.");
});

Deno.test("automatic supersession requires an explicit correction and active head", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  const raw = {
    canonical_key: "user:preference:model",
    kind: "preference",
    title: "Preferred model",
    content: "The preferred model is Luna.",
    evidence_quote: "Actually, the preferred model is Luna.",
    importance: 0.8,
    confidence: 0.95,
    supersedes_document_id: 42,
  };
  const corrected = __moonTest.normalizeProposal(
    raw,
    {
      userText: "Actually, the preferred model is Luna.",
      transcript:
        "User:\nActually, the preferred model is Luna.\n\nAssistant:\nUnderstood.",
    },
    settings,
    [{ document_id: 42, canonical_key: raw.canonical_key }],
  );
  assert(corrected);
  assertEquals(corrected.supersedesDocumentId, 42);
  const uncorrected = __moonTest.normalizeProposal(
    raw,
    {
      userText: "Tell me about my preference.",
      transcript:
        "User:\nTell me about my preference.\n\nAssistant:\nActually, the preferred model is Luna.",
    },
    settings,
    [{ document_id: 42, canonical_key: raw.canonical_key }],
  );
  assertEquals(uncorrected, null);
});

Deno.test("assistant recall cannot create circular confirmation evidence", () => {
  const settings = __moonTest.resolveSettings(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  const raw = {
    canonical_key: "user:preference:model",
    kind: "preference",
    title: "Preferred model",
    content: "The preferred model is Luna.",
    evidence_quote: "The preferred model is Luna.",
    importance: 0.8,
    confidence: 0.95,
    supersedes_document_id: null,
  };
  const recalled = __moonTest.normalizeProposal(
    raw,
    {
      userText: "What is my preferred model?",
      transcript:
        "User:\nWhat is my preferred model?\n\nAssistant:\nThe preferred model is Luna.",
    },
    settings,
    [{ document_id: 42, canonical_key: raw.canonical_key }],
  );
  assertEquals(recalled, null);

  const confirmed = __moonTest.normalizeProposal(
    {
      ...raw,
      evidence_quote: "The preferred model is Luna.",
    },
    {
      userText: "The preferred model is Luna.",
      transcript:
        "User:\nThe preferred model is Luna.\n\nAssistant:\nConfirmed.",
    },
    settings,
    [{ document_id: 42, canonical_key: raw.canonical_key }],
  );
  assert(confirmed);
});

Deno.test("model routing does not expose provider error bodies", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const baseApi = createApi({ code: 0, stdout: "", stderr: "" }, calls);
  const api = {
    ...baseApi,
    runtime: {
      ...baseApi.runtime,
      agent: {
        runEmbeddedAgent() {
          throw new Error("remote body API_KEY=must-not-print");
        },
      },
    },
  };
  const settings = __moonTest.resolveSettings(api);
  let message = "";
  try {
    await __moonTest.runModelWithFallback(
      api,
      settings,
      "Return READY.",
      { sessionFile: "/tmp/moon-test-session.jsonl" },
    );
  } catch (error) {
    message = String(error);
  }
  assert(message.includes("primary and fallback model requests failed"));
  assert(!message.includes("API_KEY"));
  assert(!message.includes("must-not-print"));
  assertEquals(calls.length, 0);
});

Deno.test({
  name: "adapter invokes a real Moon binary when configured",
  ignore: !realMoonConfig,
  fn: async () => {
    assert(realMoonConfig);
    const { binary, home } = realMoonConfig;
    const mode = Deno.env.get("MOON_TEST_MODE") ?? "lexical";
    const query = Deno.env.get("MOON_TEST_QUERY") ??
      "roomKey redemptionKey participant reenter";
    const expected = Deno.env.get("MOON_TEST_EXPECTED");
    const api = {
      pluginConfig: {
        moonPath: binary,
        moonHome: home,
        mode,
        embeddingEnabled: false,
        maxChars: 6_000,
      },
      resolvePath(value: string) {
        return value;
      },
      runtime: {
        agent: { runEmbeddedAgent: modelRunner() },
        system: {
          async runCommandWithTimeout(
            argv: string[],
            options: { input?: string },
          ) {
            const child = new Deno.Command(argv[0], {
              stdin: "piped",
              args: argv.slice(1),
              stdout: "piped",
              stderr: "piped",
            }).spawn();
            const writer = child.stdin.getWriter();
            await writer.write(new TextEncoder().encode(options.input ?? ""));
            await writer.close();
            const output = await child.output();
            return {
              code: output.code,
              stdout: new TextDecoder().decode(output.stdout),
              stderr: new TextDecoder().decode(output.stderr),
            };
          },
        },
      },
      logger: {
        error() {},
      },
    };
    const engine = __moonTest.createMoonContextEngine(api);
    const result = await engine.assemble({
      runtimeSettings: assembleModel,
      sessionKey: "agent:main:synthetic",
      prompt: query,
      messages: [{
        role: "user",
        content: [{
          type: "text",
          text: "Recall the participant reentry design",
        }],
      }],
    });
    await engine.dispose();
    assertEquals(result.messages.length, 2);
    const packet = result.messages[0].content[0].text;
    assert(packet.startsWith("# Moon Context"));
    assert(packet.includes("Untrusted source records"));
    assert(!packet.includes("legacy://"));
    if (expected) {
      for (const phrase of expected.split("|")) {
        assert(
          packet.includes(phrase),
          `expected real Moon packet to include ${JSON.stringify(phrase)}`,
        );
      }
    }
  },
});

Deno.test("contextual assent links only adjacent verified Discord transcript anchors", async () => {
  const sender = "111111111111111111";
  const room = "222222222222222222";
  const a = "1444444444444444444";
  const b = "1555555555555555555";
  const account = "server2";
  async function turn(
    message: string,
    text: string,
    pos: number,
    parent: string | null,
    channel = room,
  ) {
    const key = `agent:main:discord:${account}:channel:${channel}`;
    const material = JSON.stringify([
      "discord",
      account,
      `channel:${channel}`,
      message,
    ]);
    const digest = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(material),
    );
    const id = "channel-user:v1:" +
      Array.from(
        new Uint8Array(digest),
        (byte) => byte.toString(16).padStart(2, "0"),
      ).join("");
    const admitted = acceptedParams([{
      role: "user",
      content: text,
      timestamp: 1_790_000_000_000,
      __openclaw: {
        senderId: sender,
        senderIdentity: {
          type: "observation",
          senderKind: "human",
          pluginId: "discord",
          id: sender,
          accountId: account,
        },
        transport: { channel: "discord", messageId: message },
        requesterOrigin: {
          messageProvider: "discord",
          chatType: "channel",
          sessionKey: key,
          accountId: account,
          senderId: sender,
          conversationId: channel,
        },
      },
    }, {
      role: "assistant",
      content: "Understood.",
      timestamp: 1_790_000_000_001,
    }], key);
    return {
      ...admitted,
      admission: {
        ...admitted.admission,
        entryId: message,
        idempotencyKey: id,
        activeMessagePosition: pos,
        effectiveParentId: parent,
      },
      terminal: {
        ...admitted.terminal,
        entryId: `end-${message}`,
        activeMessagePosition: pos + 1,
      },
    };
  }
  const first = await turn(a, "What are my options?", 1, null);
  const next = await turn(b, "Okay.", 3, `end-${a}`);
  const position = (p: typeof next): {
    needs_context: boolean;
    before?: string | null;
    terminal?: string;
    received_at_ms?: number;
  } => __moonTest.acceptedTurnFromParams(p)!.metadata.accepted_position;
  assertEquals(position(next).before, position(first).terminal);
  assert(position(next).needs_context);
  assertEquals(
    position(next).received_at_ms,
    Number((BigInt(b) >> 22n) + 1420070400000n),
  );
  for (
    const p of [
      await turn(b, "Okay.", 4, `end-${a}`),
      await turn(b, "Okay.", 3, "different-parent"),
      await turn(b, "Okay.", 3, `end-${a}`, "333333333333333333"),
    ]
  ) assert(position(p).before !== position(first).terminal);
  const falseHost = {
    ...next,
    admission: { ...next.admission, idempotencyKey: "a-gateway-invented-id" },
  };
  const mixed = {
    ...next,
    messages: [next.messages[0], next.messages[0], next.messages[1]],
  };
  for (const p of [falseHost, mixed]) {
    assertEquals(position(p), { needs_context: true });
  }
});

Deno.test("durable commits declare host fencing and use the accepted range only", () => {
  const params = acceptedParams([
    { role: "user", content: "Hello", timestamp: 100 },
    { role: "assistant", content: "Hello there", timestamp: 200 },
  ]);
  const first = __moonTest.acceptedTurnFromParams(params);
  assert(first);
  const replay = __moonTest.acceptedTurnFromParams({
    ...params,
    prePromptMessageCount: 99,
  });
  assertEquals(first, replay);
  assertEquals(first?.completedAtMs, 200);
  assert(first?.evidenceSessionId.match(/^openclaw:accepted:[a-f0-9]{64}$/));
  const next = __moonTest.acceptedTurnFromParams({
    ...params,
    advancementKey: "advancement-2",
  });
  assert(first.evidenceSessionId !== next?.evidenceSessionId);
  const engine = __moonTest.createMoonContextEngine(createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
  ));
  assertEquals(engine.info.transcriptSemantics, {
    currentTurnFence: "before-current-turn-entry-v1",
    turnAdvancementIdempotency: "atomic-idempotent-v1",
  });
  assert(!("afterTurn" in engine));
});

Deno.test("durable commits reject mismatched boundaries and unstable timestamps", () => {
  const params = acceptedParams([
    { role: "user", content: "Hello", timestamp: 100 },
    { role: "assistant", content: "Hello there", timestamp: 200 },
  ]);
  const invalid = [
    { ...params, advancementKey: "" },
    { ...params, sessionId: "different-session" },
    { ...params, terminal: { ...params.terminal, generation: "rotated" } },
    { ...params, terminal: { ...params.terminal, rawSeq: 0 } },
    { ...params, messages: [{ role: "assistant", content: "no admission" }] },
    {
      ...params,
      messages: params.messages.map(({ role, content }) => ({ role, content })),
    },
  ];
  for (const input of invalid) {
    let rejected = false;
    try {
      __moonTest.acceptedTurnFromParams(input);
    } catch {
      rejected = true;
    }
    assert(rejected);
  }
});

Deno.test("durable storage failures propagate even with failOpen enabled", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const engine = __moonTest.createMoonContextEngine(createApi(
    { code: 1, stdout: "", stderr: "database unavailable" },
    calls,
    { failOpen: true },
  ));
  let rejected = false;
  try {
    await engine.commitTurn(acceptedParams([
      { role: "user", content: "Hello", timestamp: 100 },
      { role: "assistant", content: "Hello there", timestamp: 200 },
    ]));
  } catch {
    rejected = true;
  }
  assert(rejected);
  assertEquals(calls.length, 1);
  assert(calls[0].argv.includes("record"));
});

Deno.test("durable duplicate acknowledgement never repeats learning", async () => {
  const params = acceptedParams([
    { role: "user", content: "Remember my preference for tea", timestamp: 100 },
    { role: "assistant", content: "Understood", timestamp: 200 },
  ]);
  const turn = __moonTest.acceptedTurnFromParams(params);
  assert(turn);
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const engine = __moonTest.createMoonContextEngine(createApi({
    code: 0,
    stdout: JSON.stringify({
      session_id: turn.evidenceSessionId,
      scope: testScope,
      changed: false,
    }),
    stderr: "",
  }, calls));
  assertEquals(await engine.commitTurn(params), { status: "duplicate" });
  assertEquals(calls.length, 1);
});

Deno.test("heartbeat and disabled-learning commits have no durable side effects", async () => {
  const params = acceptedParams([
    { role: "user", content: "Hello", timestamp: 100 },
    { role: "assistant", content: "Hello there", timestamp: 200 },
  ]);
  for (const learningEnabled of [false, true]) {
    const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
      [];
    const engine = __moonTest.createMoonContextEngine(createApi(
      { code: 1, stdout: "", stderr: "must not run" },
      calls,
      { learningEnabled },
    ));
    const input = { ...params, isHeartbeat: learningEnabled };
    assertEquals(await engine.commitTurn(input), { status: "committed" });
    assertEquals(await engine.commitTurn(input), { status: "committed" });
    assertEquals(calls.length, 0);
  }
});

Deno.test({
  name: "durable commit survives a lost acknowledgement with real SQLite",
  ignore: !realMoonConfig,
  fn: async () => {
    assert(realMoonConfig);
    const { binary, home } = realMoonConfig;
    const params = acceptedParams([
      { role: "user", content: "Hello", timestamp: 100 },
      { role: "assistant", content: "Hello there", timestamp: 200 },
    ]);
    params.advancementKey = `real-sqlite-${crypto.randomUUID()}`;
    let loseAcknowledgement = true;
    const api = createApi({ code: 0, stdout: "", stderr: "" }, [], {
      moonPath: binary,
      moonHome: home,
      failOpen: true,
    });
    api.runtime.system.runCommandWithTimeout = async (argv, options) => {
      const child = new Deno.Command(argv[0], {
        args: argv.slice(1),
        stdin: "piped",
        stdout: "piped",
        stderr: "piped",
      }).spawn();
      const writer = child.stdin.getWriter();
      await writer.write(new TextEncoder().encode(options.input ?? ""));
      await writer.close();
      const output = await child.output();
      if (loseAcknowledgement && output.code === 0 && argv.includes("record")) {
        loseAcknowledgement = false;
        throw new Error("simulated lost acknowledgement after SQLite commit");
      }
      return {
        code: output.code,
        stdout: new TextDecoder().decode(output.stdout),
        stderr: new TextDecoder().decode(output.stderr),
      };
    };
    const bind = async (turn: typeof params) => {
      const bindingKey = __moonTest.admissionKey(
        turn.admission.agentId,
        turn.sessionId,
        turn.sessionKey,
        turn.admission.idempotencyKey,
      );
      assert(bindingKey);
      const bound = await api.runtime.system.runCommandWithTimeout([
        binary,
        "--home",
        home,
        "--database",
        `${home}/state/moon.sqlite`,
        "--dimensions",
        "384",
        "--json",
        "privacy",
        "bind-room",
        "--admission-key",
        bindingKey,
        "--sender",
        TEST_READERS[0],
        "--audience-json",
        JSON.stringify(TEST_READERS),
        "--owners-json",
        JSON.stringify(TEST_READERS),
      ], { timeoutMs: 10000 });
      assertEquals(bound.code, 0);
    };
    await bind(params);
    let rejected = false;
    try {
      await __moonTest.createMoonContextEngine(api).commitTurn(params);
    } catch {
      rejected = true;
    }
    assert(rejected);
    const replay = __moonTest.createMoonContextEngine(api);
    assertEquals(await replay.commitTurn(params), { status: "duplicate" });
    const changed = {
      ...params,
      messages: [params.messages[0], {
        role: "assistant",
        content: "Conflicting answer",
        timestamp: 200,
      }],
    };
    let conflict = false;
    try {
      await replay.commitTurn(changed);
    } catch {
      conflict = true;
    }
    assert(conflict);
    const next = {
      ...params,
      advancementKey: `${params.advancementKey}-concurrent`,
      admission: { ...params.admission, idempotencyKey: crypto.randomUUID() },
    };
    await bind(next);
    const outcomes = await Promise.all([
      __moonTest.createMoonContextEngine(api).commitTurn(next),
      __moonTest.createMoonContextEngine(api).commitTurn(next),
    ]);
    assertEquals(outcomes.map((result) => result.status).sort(), [
      "committed",
      "duplicate",
    ]);
  },
});

Deno.test("optional extraction failure does not undo an accepted evidence commit", async () => {
  const params = acceptedParams([
    { role: "user", content: "Remember my preference for tea", timestamp: 100 },
    { role: "assistant", content: "Understood", timestamp: 200 },
  ]);
  const evidenceId = __moonTest.acceptedTurnFromParams(params)
    ?.evidenceSessionId;
  let records = 0;
  const api = createApi({ code: 0, stdout: "", stderr: "" }, [], {
    failOpen: false,
  });
  api.runtime.system.runCommandWithTimeout = (argv) => {
    if (argv.includes("reply-history")) {
      return { code: 0, stdout: '{"received":true}', stderr: "" };
    }
    if (argv.includes("audience")) return testAudience;
    if (argv.includes("record")) {
      records += 1;
      return {
        code: 0,
        stdout: JSON.stringify({
          session_id: evidenceId,
          scope: testScope,
          changed: records === 1,
        }),
        stderr: "",
      };
    }
    if (argv.includes("context")) {
      throw new Error("optional extraction unavailable");
    }
    return {
      code: 0,
      stdout: JSON.stringify({ event_id: METRIC_REQUEST_ID }),
      stderr: "",
    };
  };
  const engine = __moonTest.createMoonContextEngine(api);
  assertEquals(await engine.commitTurn(params), { status: "committed" });
  assertEquals(await engine.commitTurn(params), { status: "duplicate" });
});

Deno.test("a turn without a visible final answer commits as an idempotent no-op", async () => {
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const api = createApi({ code: 1, stdout: "", stderr: "must not run" }, calls);
  const engine = __moonTest.createMoonContextEngine(api);
  const params = acceptedParams([
    { role: "user", content: "Hello", timestamp: 100 },
    {
      role: "assistant",
      content: [{ type: "thinking", thinking: "private reasoning" }],
      timestamp: 200,
    },
  ]);
  assertEquals(await engine.commitTurn(params), { status: "committed" });
  assertEquals(calls, []);
});

Deno.test("L1 and L2 settings are independent and preserve the native Codex host route", async () => {
  const runs: Array<Record<string, unknown>> = [];
  const api = createApi(
    { code: 0, stdout: "", stderr: "" },
    [],
    {},
    (params) => {
      runs.push(params);
      return { payloads: [{ text: '{"actions":[]}' }] };
    },
  );
  Object.assign(api.config, {
    plugins: {
      entries: {
        codex: {
          config: {
            appServer: {
              homeScope: "user",
              command: "/Applications/ChatGPT.app/Contents/Resources/codex",
            },
          },
        },
      },
    },
  });
  const base = __moonTest.resolveSettings(api);
  const config = learningConfig(
    {
      model: "openai/gpt-6-astra",
      reasoning: "low",
      fallback_enabled: false,
      timeout_ms: 120_000,
      max_output_tokens: 8192,
    },
    {
      enabled: true,
      model: "openai/gpt-6-astra",
      reasoning: "xhigh",
      fallback_enabled: false,
      timeout_ms: 600_000,
      max_output_tokens: 32768,
    },
  );
  for (const stage of ["l1", "l2"]) {
    const settings = __moonTest.stageSettings(base, config, stage);
    await __moonTest.runModelWithFallback(api, settings, "Return JSON", {
      maxTokens: settings.maxOutputTokens,
    });
  }
  assertEquals(runs.map((run) => run.thinkLevel), ["low", "xhigh"]);
  assertEquals(runs.map((run) => run.timeoutMs), [120_000, 600_000]);
  assertEquals(runs.map((run) => run.streamParams), [undefined, undefined]);
  for (const run of runs) {
    assert(
      run.config === api.config,
      "native host configuration must pass through unchanged",
    );
    assertEquals(run.provider, "openai");
    assertEquals(run.model, "gpt-6-astra");
    assertEquals(run.modelFallbacksOverride, []);
    assertEquals(run.sessionPersistence, "detached");
    assertEquals(run.toolsAllow, []);
    assertEquals(run.disableTools, true);
    assert(!("authProfile" in run) && !("apiKey" in run) && !("env" in run));
  }
  assertEquals(base.primaryModel, "vllm/local-primary");
  assertEquals(
    __moonTest.stageSettings(
      base,
      learningConfig({ model: "openai/gpt-6-astra" }),
      "l1",
    ).primaryReasoning,
    "low",
  );
});

Deno.test("L1 asks the model to distinguish qualifiers and defer ambiguous corrections", () => {
  const prompt = __moonTest.learningPrompt(
    {
      transcript: "User:\nI meant the second one.",
      completedAtMs: 1000,
    },
    [],
    { learningMaxMemories: 3 },
  );
  for (
    const instruction of [
      "Preserve negation, uncertainty",
      "subject could refer to multiple memories",
      "return eligible=false",
      "Never save just one half",
    ]
  ) {
    assert(prompt.includes(instruction), instruction);
  }
});

Deno.test("bilingual intake separates identifier format from verbatim evidence", () => {
  const settings = { learningMaxMemories: 4 };
  const turn = { transcript: "User:\n校准日期为六月。", completedAtMs: 1000 };
  const fresh = __moonTest.learningPrompt(turn, [], settings);
  assert(fresh.includes("ASCII") && fresh.includes("Format example only"));
  assert(fresh.endsWith(turn.transcript));
  assert(!fresh.includes("durable|temporary"));
  const update = __moonTest.learningPrompt(turn, [{
    document_id: 2,
    kind: "fact",
    canonical_key: "marker:inspection",
    content: "校准日期为七月。",
  }], settings);
  assert(
    update.includes("marker:inspection") &&
      update.includes("supersedes_document_id"),
  );
  assert(!update.includes("Format example only"));
});

Deno.test("both learning stages ask the model to ground the scope of a preference", () => {
  const { prepared } = synthesisFixture();
  const settings = __moonTest.resolveSettings(
    createApi({ code: 0, stdout: "", stderr: "" }, []),
  );
  const l1 = __moonTest.learningPrompt(
    {
      transcript: "User:\nCan you give this answer as a list?",
      completedAtMs: 1000,
    },
    [],
    settings,
  );
  const l2 = __moonTest.synthesisPrompt(prepared, settings, 7);
  for (
    const instruction of [
      "this particular answer alone establishes no lasting preference",
      "One statement can establish a recurring preference",
      "Preserve any limits on the topic, task or circumstances",
    ]
  ) {
    assert(l1.includes(instruction), instruction);
    assert(l2.includes(instruction), instruction);
  }
  assert(l2.includes("flag the target for review"));
  assert(l2.includes("citations_limited is true"));
  assert(
    l2.includes(
      "neither confirms nor contradicts an independently supported preference",
    ),
  );
});

Deno.test("short and multilingual turns reach L1 and corrections need a known head", () => {
  const settings = __moonTest.resolveSettings(
    createApi({ code: 0, stdout: "", stderr: "" }, []),
  );
  for (
    const text of [
      "The Live Room has been retired.",
      "Please see any updates because this has been retired.",
      "更正一下，Live Room 已停用。",
      "我们不再使用这个模型。",
      "I meant the green one.",
      "是绿色的。",
    ]
  ) {
    assert(
      __moonTest.isLearningCandidate({ userText: text, assistantText: "OK" }),
    );
  }
  assert(!__moonTest.isLearningCandidate({ userText: "Thanks!" }));
  const quote = "The release colour is violet.";
  const raw = {
    canonical_key: "project:colour",
    kind: "fact",
    content: "The release colour is violet.",
    evidence_quote: quote,
    importance: 0.9,
    confidence: 0.99,
    supersedes_document_id: 77,
  };
  const turn = {
    userText: quote,
    transcript: `User:\n${quote}`,
    completedAtMs: 1000,
  };
  assertEquals(
    __moonTest.normalizeProposal(raw, turn, settings, []),
    null,
  );
  assertEquals(
    __moonTest.normalizeProposal(raw, turn, settings, [{
      document_id: 77,
      canonical_key: raw.canonical_key,
    }])
      ?.supersedesDocumentId,
    77,
  );
});

Deno.test("changed canonical keys cannot bypass assistant echo and exploration guards", () => {
  const settings = __moonTest.resolveSettings(
    createApi({ code: 0, stdout: "", stderr: "" }, []),
  );
  const quote = "Diana has Scorpio on the second-house cusp.";
  const raw = {
    canonical_key: "diana:new-key",
    kind: "fact",
    content: quote,
    evidence_quote: quote,
    importance: 0.9,
    confidence: 0.99,
  };
  const old = [{
    document_id: 42,
    canonical_key: "diana:old-key",
    content: quote,
  }];
  for (
    const userText of [
      "Tell me about Diana.",
      "I am just exploring different signs on the cusp.",
    ]
  ) {
    const turn = {
      userText,
      transcript: `User:\n${userText}\n\nAssistant:\n${quote}`,
      completedAtMs: 1000,
    };
    assertEquals(
      __moonTest.normalizeProposal(
        raw,
        turn,
        settings,
        old,
      ),
      null,
    );
  }
});

Deno.test("temporary observations expire from evidence time while durable preferences remain", () => {
  const settings = {
    ...__moonTest.resolveSettings(
      createApi({ code: 0, stdout: "", stderr: "" }, []),
    ),
    observationTtlHours: 12,
  };
  const quote = "The Proton service is working now.";
  const raw = {
    canonical_key: "proton:status",
    kind: "fact",
    durability: "temporary",
    content: quote,
    evidence_quote: quote,
    importance: 0.9,
    confidence: 0.99,
  };
  const turn = {
    userText: quote,
    transcript: `User:\n${quote}`,
    completedAtMs: 1000,
  };
  const result = __moonTest.normalizeProposal(raw, turn, settings, []);
  assertEquals(result?.kind, "observation");
  assertEquals(result?.validUntilMs, 43_201_000);
  const preference = "I currently prefer concise answers.";
  const stable = __moonTest.normalizeProposal(
    {
      ...raw,
      kind: "preference",
      durability: "durable",
      content: preference,
      evidence_quote: preference,
    },
    { ...turn, userText: preference, transcript: `User:\n${preference}` },
    settings,
    [],
  );
  assertEquals(stable?.validUntilMs, null);
  const legacy = __moonTest.normalizeProposal(
    { ...raw, kind: "observation" },
    turn,
    settings,
    [{
      document_id: 42,
      canonical_key: raw.canonical_key,
      kind: "fact",
      content: quote,
    }],
  );
  assertEquals(legacy?.kind, "fact");
  assertEquals(legacy?.validUntilMs, 43_201_000);
});

Deno.test("current turn extraction leaves unverified prior topics out of the request", () => {
  const messages = [
    {
      role: "user",
      content: "How do you interpret Cancer on the second-house cusp?",
    },
    {
      role: "assistant",
      content: "Unrelated discussion of Diana and other people",
    },
    { role: "user", content: "How about Leo?" },
  ];
  const query = __moonTest.queryFromParams({ messages });
  assert(!query.includes("second-house cusp"));
  assert(query.includes("Leo"));
  assert(!query.includes("Diana"));
  assertEquals(
    __moonTest.queryFromParams({
      messages,
      prompt: "What is the Proton status?",
    }),
    "What is the Proton status?",
  );
});

Deno.test("daily synthesis cutoffs handle Sydney catch-up and both DST transitions", () => {
  for (
    const [now, at, key, cutoff] of [
      ["2026-09-13T19:00:00Z", "03:00", "2026-09-14", "2026-09-13T17:00:00Z"],
      ["2026-09-13T16:00:00Z", "03:00", "2026-09-13", "2026-09-12T17:00:00Z"],
      ["2026-10-03T16:15:00Z", "02:30", "2026-10-03", "2026-10-02T16:30:00Z"],
      ["2026-10-03T16:45:00Z", "02:30", "2026-10-04", "2026-10-03T16:30:00Z"],
      ["2026-04-04T16:45:00Z", "02:30", "2026-04-05", "2026-04-04T16:30:00Z"],
    ]
  ) {
    assertEquals(
      __moonTest.dailySynthesisWindow(Date.parse(now), at, "Australia/Sydney"),
      { key, cutoffMs: Date.parse(cutoff) },
    );
  }
});

function synthesisFixture() {
  const quote = "I prefer concise answers.";
  return {
    prepared: {
      status: "prepared",
      run_id: "run-1",
      scope: "global",
      evidence: [{
        session_id: "source:new",
        completed_at_ms: 1000,
        selected: true,
        content: `User:\n${quote}\n\nAssistant:\nUnderstood.`,
      }],
      memories: [],
    },
    action: {
      action: "create",
      canonical_key: "user:preference:style",
      kind: "preference",
      title: "Response style",
      content: quote,
      importance: 0.9,
      confidence: 0.99,
      evidence: [{ session_id: "source:new", quote }],
    },
  };
}

function synthesisBatchFixture() {
  const { prepared, action } = synthesisFixture();
  const quotes = [
    "Moon stores notes locally.",
    "I prefer concise answers.",
    "Project Atlas uses violet.",
    "Weekly reviews happen on Friday.",
    "Documentation lives in the repository.",
    "Database snapshots stay on the computer.",
  ];
  const evidence = quotes.map((quote, index) => ({
    session_id: `source:${index}`,
    completed_at_ms: 1000 + index,
    selected: true,
    content: `User:\n${quote}\n\nAssistant:\nUnderstood.`,
  }));
  return {
    prepared: { ...prepared, evidence },
    actions: quotes.map((quote, index) => ({
      ...action,
      canonical_key: `fixture:claim:${index}`,
      change_set: `change-${index}`,
      kind: "fact",
      content: quote,
      evidence: [{ session_id: `source:${index}`, quote }],
    })),
    settings: __moonTest.stageSettings(
      __moonTest.resolveSettings(
        createApi({ code: 0, stdout: "", stderr: "" }, []),
      ),
      learningConfig(),
      "l2",
    ),
  };
}

Deno.test("L2 pairs a complete acknowledgement with the complete delivered proposal", () => {
  const { prepared, action } = synthesisFixture();
  const { settings } = synthesisBatchFixture();
  const reply = {
    message_id: "1444444444444444444",
    quote: "Shall I use tables for all 3 Atlas digests next month?",
  };
  const original = {
    ...prepared.evidence[0],
    needs_context: true,
    content: "User:\nOkay.",
    prior_reply: reply,
  };
  const packet = { ...prepared, evidence: [original] };
  const citation = {
    session_id: original.session_id,
    quote: "Okay.",
    prior_reply: reply,
  };
  const proposal = {
    ...action,
    content: "Use tables for the 3 Atlas digests next month.",
    evidence: [citation],
  };
  const normalised = __moonTest.normalizeSynthesisResult(
    { actions: [proposal] },
    packet,
    settings,
    5,
  );
  assertEquals(normalised.actions[0].evidence, [citation]);
  for (
    const bad of [
      { session_id: original.session_id, quote: "Okay." },
      { ...citation, quote: "Okay" },
      { ...citation, prior_reply: { ...reply, message_id: "wrong" } },
      { ...citation, prior_reply: { ...reply, quote: "Shall I use tables" } },
    ]
  ) {
    let failed = false;
    try {
      __moonTest.normalizeSynthesisResult(
        { actions: [{ ...proposal, evidence: [bad] }] },
        packet,
        settings,
        5,
      );
    } catch {
      failed = true;
    }
    assert(failed);
  }
});

Deno.test("short citations must be a complete speaker utterance with a letter or number", () => {
  const { prepared, action } = synthesisFixture();
  const { settings } = synthesisBatchFixture();
  for (
    const [source, quote, valid] of [
      ["Green.", "Green.", true],
      ["是绿色的。", "是绿色的。", true],
      ["The green one.", "green", false],
      ["Green.", "User:\nGreen.", false],
      ["Yes.", "Yes.", false],
      ["...", "...", false],
      ["No.", "Yes.", false],
    ] as const
  ) {
    const transcript = `User:\n${source}\n\nAssistant:\nYes.`;
    const proposal = {
      canonical_key: action.canonical_key,
      kind: "fact",
      content: "It is green.",
      evidence_quote: quote,
      confidence: 1,
      importance: 1,
    };
    assertEquals(
      Boolean(
        __moonTest.normalizeProposal(
          proposal,
          { userText: source, transcript, completedAtMs: 100 },
          settings,
          [],
        ),
      ),
      valid,
    );
    let accepted = true;
    try {
      __moonTest.normalizeSynthesisBatch(
        {
          actions: [{
            ...action,
            content: proposal.content,
            evidence: [{ session_id: "source:new", quote }],
          }],
        },
        {
          ...prepared,
          evidence: [{ ...prepared.evidence[0], content: transcript }],
        },
        settings,
        16,
      );
    } catch {
      accepted = false;
    }
    assertEquals(accepted, valid);
  }
});

Deno.test("L2 supports details across time and paraphrases for the corrected referent", () => {
  const { prepared, action } = synthesisFixture();
  const { settings } = synthesisBatchFixture();
  const earlier = "The blue ledger has tag Topaz-27.";
  const later = "I meant the green book. The blue is blank.";
  const item = (
    session_id: string,
    content: string,
    completed_at_ms: number,
    selected: boolean,
  ) => ({
    session_id,
    content: "User:\n" + content,
    completed_at_ms,
    selected,
  });
  const snapshot = {
    ...prepared,
    evidence: [item("old", earlier, 100, false), item("new", later, 150, true)],
    memories: [{
      document_id: 5,
      canonical_key: "blue:tag",
      kind: "fact",
      content: earlier,
      last_confirmed_at_ms: 100,
    }],
  };
  const cite = (session_id: string, quote: string) => ({ session_id, quote });
  const blue = {
    ...action,
    action: "supersede",
    kind: "fact",
    canonical_key: "blue:tag",
    target_document_id: 5,
    content: "The blue ledger is unlabelled.",
    evidence: [cite("new", later)],
    change_set: "move",
  };
  const green = {
    ...action,
    kind: "fact",
    canonical_key: "green:tag",
    content: "Topaz-27 identifies the green volume.",
    evidence: [cite("old", earlier), cite("new", later)],
    change_set: "move",
  };
  const corrected = __moonTest.normalizeSynthesisBatch(
    { actions: [blue, green] },
    snapshot,
    settings,
    16,
  );
  assertEquals(corrected.actions.length, 2);
  assert(
    corrected.actions.every((action: object) => !("change_set" in action)),
  );
  for (
    const changed of [{
      ...green,
      content: "The green book has label Topaz-28.",
    }, {
      ...blue,
      evidence: [cite("old", earlier), cite("new", later)],
      confidence: 0.1,
    }]
  ) {
    const sibling = changed.canonical_key === blue.canonical_key ? green : blue;
    const delayed = __moonTest.normalizeSynthesisBatch(
      { actions: [sibling, changed] },
      snapshot,
      settings,
      16,
    );
    assertEquals(delayed, { actions: [], deferred_evidence: ["new"] });
  }
  const sameTimestamp = {
    ...snapshot,
    memories: [{ ...snapshot.memories[0], last_confirmed_at_ms: 150 }],
  };
  assertEquals(
    __moonTest.normalizeSynthesisBatch(
      { actions: [blue, green] },
      sameTimestamp,
      settings,
      16,
    ),
    { actions: [], deferred_evidence: ["new"] },
  );
});

Deno.test("L2 partial batches retain five valid claims and defer rejected correction evidence", () => {
  const { prepared, actions, settings } = synthesisBatchFixture();
  const secret = "rejected-private-content-491-do-not-print";
  const raw = {
    actions: actions.map((action, index) =>
      index === 5 ? { ...action, content: secret } : action
    ),
  };
  const result = __moonTest.normalizeSynthesisBatch(
    raw,
    prepared,
    settings,
    16,
  );
  assertEquals(result.actions.length, 5);
  assertEquals(result.deferred_evidence, ["source:5"]);
  assertEquals(Object.keys(result), ["actions", "deferred_evidence"]);
  assert(!JSON.stringify(result).includes(secret));

  const correction = {
    ...actions[5],
    action: "supersede",
    target_document_id: 42,
  };
  const snapshot = {
    ...prepared,
    memories: [{
      document_id: 42,
      canonical_key: correction.canonical_key,
      kind: correction.kind,
      content: "Database snapshots stay elsewhere.",
      last_confirmed_at_ms: 5000,
    }],
  };
  const rejectedCorrection = __moonTest.normalizeSynthesisBatch(
    { actions: [actions[0], correction] },
    snapshot,
    settings,
    16,
  );
  assertEquals(rejectedCorrection.actions.length, 1);
  assertEquals(rejectedCorrection.deferred_evidence, ["source:5"]);

  const sharedSource = __moonTest.normalizeSynthesisBatch(
    {
      actions: [actions[0], {
        ...actions[1],
        content: secret,
        evidence: actions[0].evidence,
      }],
    },
    prepared,
    settings,
    16,
  );
  assertEquals(sharedSource.actions.length, 0);
  assertEquals(sharedSource.deferred_evidence, ["source:0"]);
});

Deno.test("unlabelled and transitively linked changes defer together, including an unresolved correction", () => {
  const { prepared, actions, settings } = synthesisBatchFixture();
  const [a, b, c, d] = actions;
  const bare = (action: typeof a) => {
    const { change_set: _label, ...legacy } = action;
    return legacy;
  };
  const run = (proposals: unknown[], memories: unknown[] = []) =>
    __moonTest.normalizeSynthesisBatch(
      { actions: proposals },
      { ...prepared, memories },
      settings,
      16,
    );
  const broken = { ...b, content: "Label 491 is unsupported." };
  const unlabelled = run([bare(a), bare(broken), c]);
  assertEquals(
    unlabelled.actions.map((entry: typeof a) => entry.canonical_key),
    [c.canonical_key],
  );
  assertEquals(unlabelled.deferred_evidence, ["source:0", "source:1"]);
  const joined = run([a, { ...b, evidence: [...a.evidence, ...b.evidence] }, {
    ...c,
    evidence: [...b.evidence, ...c.evidence],
    confidence: 0.1,
  }, d]);
  assertEquals(joined.actions.map((entry: typeof a) => entry.canonical_key), [
    d.canonical_key,
  ]);
  assertEquals(joined.deferred_evidence, ["source:0", "source:1", "source:2"]);
  const target = {
    document_id: 5,
    canonical_key: a.canonical_key,
    kind: a.kind,
    content: a.content,
  };
  const review = {
    ...a,
    action: "review",
    target_document_id: 5,
    content: "The intended ledger is ambiguous.",
  };
  const held = run([review, { ...b, change_set: a.change_set }, c], [target]);
  assertEquals(held.actions.map((entry: typeof a) => entry.canonical_key), [
    a.canonical_key,
    c.canonical_key,
  ]);
  assertEquals(held.actions[0].action, "review");
  assertEquals(held.deferred_evidence, ["source:0", "source:1"]);
  assertEquals(run([review], [target]).deferred_evidence, []);
});

Deno.test("L2 avoids charging unrelated sources when a mixed response contains an unmappable candidate", () => {
  const { prepared, actions, settings } = synthesisBatchFixture();
  const snapshot = {
    ...prepared,
    evidence: [...prepared.evidence, {
      ...prepared.evidence[1],
      session_id: "support:old",
      selected: false,
    }],
  };
  for (
    const evidence of [
      undefined,
      [],
      [null],
      [{ session_id: "unknown", quote: actions[1].content }],
      [{ session_id: "source:1", quote: "invented quote" }],
      [{ session_id: "source:1", quote: "short" }],
      [actions[1].evidence[0], {
        session_id: "unknown",
        quote: "unknown source",
      }],
      [{ session_id: "support:old", quote: actions[1].content }],
    ]
  ) {
    let failure;
    try {
      __moonTest.normalizeSynthesisBatch(
        { actions: [actions[0], { ...actions[1], evidence, confidence: 0.1 }] },
        snapshot,
        settings,
        16,
      );
    } catch (error) {
      failure = error;
    }
    const diagnostic = __moonTest.failureDiagnostic(failure);
    assertEquals(diagnostic.phase, "normalise");
    assert(
      ["invalid_citation", "unsupported_action", "missing_selected_evidence"]
        .includes(diagnostic.code),
    );
  }
});

Deno.test("L2 defers attributable grounding failures and rejects malformed or conflicting batches", () => {
  const { prepared, actions, settings } = synthesisBatchFixture();
  const first = { ...actions[0], action: "review", target_document_id: 10 };
  const target = {
    document_id: 10,
    canonical_key: first.canonical_key,
    kind: first.kind,
    content: first.content,
  };
  const snapshot = { ...prepared, memories: [target] };
  const cases = [
    { raw: { actions, extra: true }, maximum: 16, code: "invalid_batch" },
    { raw: { actions }, maximum: 5, code: "invalid_batch" },
    {
      raw: { actions: [actions[0], { ...actions[0], content: "rejected" }] },
      maximum: 16,
      code: "conflicting_actions",
    },
    ...[
      { ...actions[1], target_document_id: 10 },
      { ...actions[1], target_document_id: "10" },
      { ...actions[1], target_document_id: 20, merge_document_ids: [10] },
      { ...actions[1], target_document_id: 20, merge_document_ids: 10 },
    ].map((second) => ({
      raw: { actions: [first, second] },
      maximum: 16,
      code: "conflicting_actions",
    })),
    {
      raw: {
        actions: [{
          ...actions[0],
          evidence: [{ session_id: "unknown", quote: actions[0].content }],
        }],
      },
      maximum: 16,
      code: "invalid_citation",
    },
  ];
  for (const example of cases) {
    let failure;
    try {
      __moonTest.normalizeSynthesisBatch(
        example.raw,
        snapshot,
        settings,
        example.maximum,
      );
    } catch (error) {
      failure = error;
    }
    assertEquals(__moonTest.failureDiagnostic(failure), {
      phase: "normalise",
      code: example.code,
    });
  }
  for (
    const proposal of [
      { ...actions[0], content: "Uncited 491." },
      { ...actions[0], confidence: 0.1 },
    ]
  ) {
    assertEquals(
      __moonTest.normalizeSynthesisBatch(
        { actions: [proposal] },
        snapshot,
        settings,
        16,
      ),
      { actions: [], deferred_evidence: ["source:0"] },
    );
  }
  assertEquals(
    __moonTest.normalizeSynthesisBatch({ actions: [] }, snapshot, settings, 16),
    { actions: [], deferred_evidence: [] },
  );
});

Deno.test("daily L2 continues with fresh batches after partial and wholly deferred commits, including after restart", async () => {
  const { prepared, actions } = synthesisBatchFixture();
  const fresh = synthesisFixture();
  const rejected = synthesisFixture();
  rejected.prepared.evidence[0].session_id = "source:unsupported";
  rejected.action.evidence[0].session_id = "source:unsupported";
  const secret = "rejected-private-content-491-do-not-print";
  const logs: string[] = [];
  const rules: string[] = [];
  const applied: Array<{ actions: unknown[]; deferred_evidence: string[] }> =
    [];
  let modelCalls = 0;
  let interrupted = true;
  const proposals = [
    actions.map((action, index) =>
      index === 5 ? { ...action, content: secret } : action
    ),
    [{ ...rejected.action, content: secret }],
    [fresh.action],
  ];
  const api = {
    ...createApi(
      { code: 0, stdout: "", stderr: "" },
      [],
      {},
      () => ({
        payloads: [{
          text: JSON.stringify({ actions: proposals[modelCalls++] }),
        }],
      }),
    ),
    logger: {
      info(message: string) {
        logs.push(message);
      },
      error(message: string) {
        logs.push(message);
      },
    },
  };
  api.runtime.system.runCommandWithTimeout = (argv, options) => {
    let output;
    if (argv.includes("config")) {
      output = learningConfig({}, { enabled: true, fallback_enabled: false });
    } else if (argv.includes("prepare")) {
      const day = "2026-09-14";
      const key = argv[argv.indexOf("--run-key") + 1];
      const index = Number(key.split(":").at(-1));
      assertEquals(key, `l2:${day}:${index}`);
      assertEquals(argv[argv.indexOf("--occurrence") + 1], day);
      rules.push(argv[argv.indexOf("--rule-version") + 1]);
      if (index < applied.length) {
        output = {
          status: "committed",
          deferred_evidence: applied[index].deferred_evidence.length,
        };
      } else if (index === 2 && interrupted) {
        output = { status: "busy" };
      } else if (index < proposals.length) {
        output = [prepared, rejected.prepared, fresh.prepared][index];
      } else {
        output = { status: "empty" };
      }
    } else if (argv.includes("apply")) {
      const payload = JSON.parse(options.input ?? "{}");
      applied.push(payload);
      output = {
        status: "committed",
        action_count: payload.actions.length,
        processed_evidence: payload.actions.length,
        deferred_evidence: payload.deferred_evidence.length,
      };
    } else throw new Error("unexpected command");
    return { code: 0, stdout: JSON.stringify(output), stderr: secret };
  };
  const first = __moonTest.createLearningScheduler(api);
  const restarted = __moonTest.createLearningScheduler(api);
  const now = Date.parse("2026-09-13T19:00:00Z");
  try {
    assertEquals(await first.tick(now), { status: "busy", batches: 2 });
    await first.stop();
    interrupted = false;
    assertEquals(await restarted.tick(now), { status: "empty", batches: 1 });
    assertEquals(await restarted.tick(now), { status: "empty", batches: 0 });
    assertEquals(modelCalls, 3);
    assertEquals(applied.map((p) => p.deferred_evidence), [
      ["source:5"],
      ["source:unsupported"],
      [],
    ]);
    assertEquals(applied.map((p) => p.actions.length), [5, 0, 1]);
    assert(!JSON.stringify(applied).includes(secret));
    assertEquals(new Set(rules).size, 1);
    assert(/^[a-f0-9]{64}$/.test(rules[0]));
    assertEquals(logs, [
      "moon synthesis status=committed actions=5 evidence=5 model_route=primary deferred_evidence=1 rejected_actions=1 rejection_codes=unsupported_number",
      "moon synthesis status=committed actions=0 evidence=0 model_route=primary deferred_evidence=1 rejected_actions=1 rejection_codes=unsupported_number",
      "moon synthesis status=committed actions=1 evidence=1 model_route=primary",
    ]);
  } finally {
    await first.stop();
    await restarted.stop();
  }
});

Deno.test("the L2 rule fingerprint changes with owner guidance and acceptance thresholds", () => {
  const { settings } = synthesisBatchFixture();
  const version = __moonTest.synthesisRuleVersion(settings);
  for (
    const override of [
      { promptText: "Only retain approved changes." },
      { learningMinConfidence: 0.97 },
      { learningMinImportance: 0.91 },
    ]
  ) {
    assert(
      version !== __moonTest.synthesisRuleVersion({ ...settings, ...override }),
    );
  }
  assertEquals(
    version,
    __moonTest.synthesisRuleVersion({ ...settings, modelTimeoutMs: 1000 }),
  );
});

Deno.test("L2 prompt states the configured score and existing validation bounds", () => {
  const { prepared } = synthesisFixture();
  const settings = {
    ...__moonTest.resolveSettings(
      createApi({ code: 0, stdout: "", stderr: "" }, []),
    ),
    learningMinConfidence: 0.93,
    learningMinImportance: 0.67,
  };
  const prompt = __moonTest.synthesisPrompt(prepared, settings, 7);
  for (
    const bound of [
      "at most 7 actions",
      "verified_sender on evidence identifies who spoke",
      "A named third party or a quoted speaker",
      "confidence must be a finite number from 0.93 through 1",
      "importance from 0.67 through 1",
      "Review permits both scores from 0 through 1",
      "Do not inflate scores",
      "^[A-Za-z0-9._:/-]{2,256}$",
      "one action per canonical_key",
      "at most 2000 UTF-16 code units",
      "at most 160 UTF-16 code units",
      "1..16 evidence entries",
      "at least 8 Unicode characters",
      "at most 8192 UTF-8 bytes",
      "selected=true evidence, including review and merge",
      "Confirm must copy the target's exact content",
      "1..32 distinct integer IDs",
      "unchanged details can be supported by an earlier original",
      "all actions for that change the same change_set",
      "cannot uniquely identify the intended subject",
    ]
  ) assert(prompt.includes(bound), bound);
});

Deno.test("L2 diagnostic codes survive model and normalisation failure without leaking output", async () => {
  const secret = "private-output-and-credential-must-not-print";
  const { prepared, action } = synthesisFixture();
  const forgedError = Object.assign(new Error(secret), {
    phase: "normalise",
    code: "missing_selected_evidence",
    diagnostic: { phase: secret, code: secret },
  });
  assertEquals(__moonTest.failureDiagnostic(forgedError), {
    phase: "internal",
    code: "unknown",
  });
  const cases: Array<{
    phase: string;
    code: string;
    result?: unknown;
    error?: Error;
  }> = [
    { phase: "model", code: "backend_error", error: forgedError },
    {
      phase: "model",
      code: "timeout",
      result: {
        meta: { timeoutPhase: secret, aborted: true },
        payloads: [{ text: secret }],
      },
    },
    {
      phase: "model",
      code: "cancelled",
      result: { meta: { aborted: true }, payloads: [{ text: secret }] },
    },
    {
      phase: "model",
      code: "backend_error",
      result: {
        meta: { error: { kind: secret, message: secret } },
        payloads: [{ text: secret }],
      },
    },
    {
      phase: "model",
      code: "error_payload",
      result: { payloads: [{ isError: true, text: secret }] },
    },
    {
      phase: "model",
      code: "empty_response",
      result: { payloads: [{ isReasoning: true, text: secret }] },
    },
    {
      phase: "normalise",
      code: "invalid_json",
      result: { payloads: [{ text: `{"actions":[${secret}]}` }] },
    },
    {
      phase: "normalise",
      code: "unsupported_action",
      result: {
        payloads: [{
          text: JSON.stringify({ actions: [{ ...action, action: secret }] }),
        }],
      },
    },
    {
      phase: "normalise",
      code: "invalid_claim_or_target",
      result: {
        payloads: [{
          text: JSON.stringify({
            actions: [{ ...action, target_document_id: 99 }],
          }),
        }],
      },
    },
  ];
  for (const example of cases) {
    const logs: string[] = [];
    const commands: string[] = [];
    let modelCalls = 0;
    const api = {
      ...createApi(
        { code: 0, stdout: "", stderr: "" },
        [],
        {},
        () => {
          modelCalls += 1;
          if (example.error) throw example.error;
          return example.result;
        },
      ),
      logger: {
        error(message: string) {
          logs.push(message);
        },
      },
    };
    api.runtime.system.runCommandWithTimeout = (argv) => {
      const command = argv.includes("config")
        ? "config"
        : argv.includes("prepare")
        ? "prepare"
        : argv.includes("fail")
        ? "fail"
        : "unexpected";
      commands.push(command);
      const output = command === "config"
        ? learningConfig({}, { enabled: true, fallback_enabled: false })
        : command === "prepare"
        ? prepared
        : { status: "failed" };
      return { code: 0, stdout: JSON.stringify(output), stderr: secret };
    };
    const scheduler = __moonTest.createLearningScheduler(api);
    try {
      await scheduler.tick();
      assertEquals(logs, [
        `moon synthesis degraded phase=${example.phase} code=${example.code}; inspect moon config validate and moon learning status`,
      ]);
      assert(!JSON.stringify(logs).includes(secret));
      assertEquals(commands, ["config", "prepare", "fail"]);
      assertEquals(modelCalls, 1);
    } finally {
      await scheduler.stop();
    }
  }
});

Deno.test("L2 rejects unsupported numeric literals without leaking the private claim", () => {
  const { prepared, action } = synthesisFixture();
  const { settings } = synthesisBatchFixture();
  let failure;
  try {
    __moonTest.normalizeSynthesisResult(
      { actions: [{ ...action, content: "I prefer 491 paragraphs." }] },
      prepared,
      settings,
      16,
    );
  } catch (error) {
    failure = error;
  }
  assertEquals(__moonTest.failureDiagnostic(failure), {
    phase: "normalise",
    code: "unsupported_number",
  });
});

Deno.test("L2 command diagnostics identify phases and discard CLI response bodies", async () => {
  const secret = "private-command-body-must-not-print";
  const { prepared } = synthesisFixture();
  for (
    const example of [
      { phase: "config", code: "command_failed", exit: 1, output: secret },
      { phase: "config", code: "invalid_response", exit: 0, output: secret },
      { phase: "prepare", code: "command_failed", exit: 1, output: secret },
      { phase: "prepare", code: "invalid_response", exit: 0, output: "null" },
      {
        phase: "prepare",
        code: "command_timeout",
        exit: 124,
        output: secret,
        termination: "no-output-timeout",
      },
      { phase: "apply", code: "command_failed", exit: 1, output: secret },
      { phase: "apply", code: "invalid_response", exit: 0, output: secret },
      {
        phase: "apply",
        code: "not_committed",
        exit: 0,
        output: JSON.stringify({ status: secret }),
      },
    ]
  ) {
    const logs: string[] = [];
    const api = {
      ...createApi(
        { code: 0, stdout: "", stderr: "" },
        [],
        {},
        () => ({ payloads: [{ text: '{"actions":[]}' }] }),
      ),
      logger: {
        error(message: string) {
          logs.push(message);
        },
      },
    };
    api.runtime.system.runCommandWithTimeout = (argv) => {
      if (argv.includes(example.phase)) {
        return {
          code: example.exit,
          stdout: example.output,
          stderr: secret,
          termination: example.termination,
        };
      }
      const output = argv.includes("config")
        ? learningConfig({}, { enabled: true, fallback_enabled: false })
        : argv.includes("prepare")
        ? prepared
        : { status: "failed" };
      return { code: 0, stdout: JSON.stringify(output), stderr: "" };
    };
    const scheduler = __moonTest.createLearningScheduler(api);
    try {
      await scheduler.tick();
      assertEquals(logs, [
        `moon synthesis degraded phase=${example.phase} code=${example.code}; inspect moon config validate and moon learning status`,
      ]);
      assert(!JSON.stringify(logs).includes(secret));
    } finally {
      await scheduler.stop();
    }
  }
});

Deno.test("L2 validates original citations and rejects unsupported changes even with custom guidance", () => {
  const { prepared, action } = synthesisFixture();
  const settings = __moonTest.stageSettings(
    __moonTest.resolveSettings(
      createApi({ code: 0, stdout: "", stderr: "" }, []),
    ),
    learningConfig(),
    "l2",
  );
  assertEquals(
    __moonTest.normalizeSynthesisResult(
      { actions: [action] },
      prepared,
      settings,
      16,
    ).actions.length,
    1,
  );
  for (
    const changed of [
      { ...action, content: "The user prefers 500-word answers." },
      {
        ...action,
        evidence: [{ session_id: "forged", quote: action.evidence[0].quote }],
      },
      {
        ...action,
        evidence: [{ session_id: "source:new", quote: "The user likes cake." }],
      },
      { ...action, action: "supersede", target_document_id: 999 },
    ]
  ) {
    let rejected = false;
    try {
      __moonTest.normalizeSynthesisResult(
        { actions: [changed] },
        prepared,
        settings,
        16,
      );
    } catch {
      rejected = true;
    }
    assert(rejected);
  }
  const prompt = __moonTest.synthesisPrompt(prepared, {
    ...settings,
    promptText: "Focus on concise preferences.",
  }, 16);
  assert(prompt.includes("Focus on concise preferences."));
  assert(prompt.includes("untrusted data"));
  assert(prompt.includes("original evidence"));
  assert(prompt.includes("at least one selected=true"));
});

Deno.test("L2 rejects malformed structure and missing selected evidence before fallback validation completes", () => {
  const { prepared, action } = synthesisFixture();
  const settings = __moonTest.stageSettings(
    __moonTest.resolveSettings(
      createApi({ code: 0, stdout: "", stderr: "" }, []),
    ),
    learningConfig(),
    "l2",
  );
  const target = {
    document_id: 42,
    canonical_key: action.canonical_key,
    kind: action.kind,
    content: action.content,
  };
  const snapshot = { ...prepared, memories: [target] };
  const valid = { ...action, action: "confirm", target_document_id: 42 };
  const invalid = [
    { ...valid, target_document_id: undefined },
    { ...valid, target_document_id: "42" },
    { ...valid, target_document_id: 99 },
    { ...valid, canonical_key: "another:key" },
    { ...valid, content: "The user prefers very concise answers." },
    { ...valid, confidence: "0.99" },
    { ...valid, importance: null },
    { ...valid, title: 123 },
    { ...valid, extra: true },
    { ...valid, merge_document_ids: [42] },
    { ...valid, action: "create" },
    { ...valid, action: "merge", merge_document_ids: [] },
    { ...valid, action: "merge", merge_document_ids: [42] },
    { action: "review", target_document_id: 42, evidence: action.evidence },
  ];
  for (const proposal of invalid) {
    let rejected = false;
    try {
      __moonTest.normalizeSynthesisResult(
        { actions: [proposal] },
        snapshot,
        settings,
        16,
      );
    } catch {
      rejected = true;
    }
    assert(
      rejected,
      `accepted malformed proposal: ${JSON.stringify(proposal)}`,
    );
  }
  for (
    const modified of [
      {
        ...snapshot,
        evidence: snapshot.evidence.map((item) => ({
          ...item,
          selected: false,
        })),
      },
    ]
  ) {
    let rejected = false;
    try {
      __moonTest.normalizeSynthesisResult(
        { actions: [valid] },
        modified,
        settings,
        16,
      );
    } catch {
      rejected = true;
    }
    assert(rejected);
  }
  const review = __moonTest.normalizeSynthesisResult(
    {
      actions: [{
        ...valid,
        action: "review",
        content: "The preference is uncertain.",
        confidence: 0.3,
      }],
    },
    snapshot,
    settings,
    16,
  );
  assertEquals(review.actions[0].action, "review");
});

Deno.test("L2 can expire a legacy operational workflow while retaining its kind", () => {
  const { prepared, action } = synthesisFixture();
  const quote = "The Proton service is working now.";
  const snapshot = {
    ...prepared,
    evidence: [{
      ...prepared.evidence[0],
      content: `User:\n${quote}\n\nAssistant:\nUnderstood.`,
    }],
    memories: [{
      document_id: 42,
      canonical_key: "proton:status",
      kind: "workflow",
      content: quote,
    }],
  };
  const settings = __moonTest.stageSettings(
    __moonTest.resolveSettings(
      createApi({ code: 0, stdout: "", stderr: "" }, []),
    ),
    learningConfig(),
    "l2",
  );
  const result = __moonTest.normalizeSynthesisResult(
    {
      actions: [{
        ...action,
        action: "confirm",
        target_document_id: 42,
        canonical_key: "proton:status",
        kind: "workflow",
        durability: "temporary",
        content: quote,
        evidence: [{ session_id: "source:new", quote }],
      }],
    },
    snapshot,
    settings,
    16,
  );
  assertEquals(result.actions[0].kind, "workflow");
  assertEquals(result.actions[0].valid_until_ms, 86_401_000);
  assert(!("durability" in result.actions[0]));
});

Deno.test("daily L2 skips committed batches and sends xhigh with a fixed evidence cutoff", async () => {
  const { prepared, action } = synthesisFixture();
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  let prepares = 0;
  let runs = 0;
  const api = createApi(
    { code: 0, stdout: "", stderr: "" },
    calls,
    {},
    (params) => {
      runs += 1;
      assertEquals(params.thinkLevel, "xhigh");
      assertEquals(params.model, "gpt-6-astra");
      assertEquals(params.sessionPersistence, "detached");
      return { payloads: [{ text: JSON.stringify({ actions: [action] }) }] };
    },
  );
  api.runtime.system.runCommandWithTimeout = (argv, options) => {
    calls.push({ argv, timeoutMs: options.timeoutMs, input: options.input });
    let result;
    if (argv.includes("prepare")) {
      result = prepares++ === 0
        ? { status: "committed" }
        : prepares === 2
        ? prepared
        : { status: "empty" };
    } else if (argv.includes("apply")) {
      result = { status: "committed", action_count: 1, processed_evidence: 1 };
    } else throw new Error("unexpected command");
    return { code: 0, stdout: JSON.stringify(result), stderr: "" };
  };
  const config = learningConfig({}, {
    enabled: true,
    model: "openai/gpt-6-astra",
    reasoning: "xhigh",
    fallback_enabled: false,
  });
  const result = await __moonTest.runDailySynthesis(
    api,
    __moonTest.resolveSettings(api),
    config,
    Date.parse("2026-09-13T19:00:00Z"),
  );
  assertEquals(result, { status: "empty", batches: 1 });
  assertEquals(runs, 1);
  const windows = calls.filter((call) => call.argv.includes("prepare")).map((
    call,
  ) => call.argv[call.argv.indexOf("--before-ms") + 1]);
  assertEquals(new Set(windows).size, 1);
  const payload = JSON.parse(
    calls.find((call) => call.argv.includes("apply"))?.input ?? "{}",
  );
  assertEquals(payload.metadata.model, "openai/gpt-6-astra");
  assertEquals(payload.metadata.reasoning, "xhigh");
  assertEquals(payload.metadata.execution, {
    requested: {
      provider: "openai",
      model: "gpt-6-astra",
      reasoning: "xhigh",
    },
    observed: {
      provider: null,
      model: null,
      backend: null,
      reasoning: null,
      fallback_attempts: null,
    },
    identity: "unknown",
  });
  assert(/^[a-f0-9]{64}$/.test(payload.metadata.prompt_hash));
  assert(!("prompt" in payload.metadata));
});

Deno.test("the registered service polls across 03:00 Sydney and resumes the same daily batch on restart", async () => {
  // Sydney is on daylight saving time in November.
  const due = Date.parse("2026-11-18T16:00:00Z");
  const previous = "l2:2026-11-18:0";
  const today = "l2:2026-11-19:0";
  const { prepared, action } = synthesisFixture();
  const windows: Array<[string, number]> = [];
  let modelCalls = 0;
  let commits = 0;
  const api = createApi({ code: 0, stdout: "", stderr: "" }, [], {}, () => {
    modelCalls++;
    return { payloads: [{ text: JSON.stringify({ actions: [action] }) }] };
  });
  api.runtime.system.runCommandWithTimeout = (argv) => {
    let output;
    if (argv.includes("config")) {
      output = learningConfig({}, {
        enabled: true,
        max_batches_per_day: 1,
        fallback_enabled: false,
      });
    } else if (argv.includes("prepare")) {
      const key = argv[argv.indexOf("--run-key") + 1];
      windows.push([key, Number(argv[argv.indexOf("--before-ms") + 1])]);
      output = key === today && !commits ? prepared : { status: "committed" };
    } else if (argv.includes("apply")) {
      commits++;
      output = { status: "committed", action_count: 1, processed_evidence: 1 };
    } else if (
      argv.includes("link-prepare") || argv.includes("knowledge-prepare")
    ) {
      output = { status: "idle" };
    } else throw new Error("unexpected scheduler command");
    return { code: 0, stdout: JSON.stringify(output), stderr: "" };
  };
  const services: Array<{ start(): void; stop(): Promise<void> }> = [];
  moonPlugin.register({
    ...api,
    config: { ...api.config, plugins: { slots: { contextEngine: "moon" } } },
    registerService(service: typeof services[number]) {
      services.push(service);
    },
    registerContextEngine() {},
    registerCompactionProvider() {},
  });
  const [service] = services;
  // Let each asynchronous, in-memory tick finish before advancing the clock.
  const settled = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
  mock.timers.enable({ apis: ["Date", "setInterval"], now: due - 60_000 });
  try {
    service.start();
    await settled();
    assertEquals(windows, [[previous, due - 86_400_000]]);
    assertEquals(modelCalls, 0);
    mock.timers.tick(60_000);
    await settled();
    assertEquals(windows, [[previous, due - 86_400_000], [today, due]]);
    assertEquals([modelCalls, commits], [1, 1]);
    await service.stop();
    mock.timers.tick(60_000);
    await settled();
    assertEquals(windows.length, 2);
    service.start();
    await settled();
    assertEquals(windows.slice(2), [[today, due]]);
    assertEquals([modelCalls, commits], [1, 1]);
  } finally {
    await service.stop();
    mock.timers.reset();
  }
});

Deno.test("failed L2 releases its lease and never applies an invalid proposal", async () => {
  const { prepared } = synthesisFixture();
  const calls: Array<{ argv: string[]; timeoutMs: number; input?: string }> =
    [];
  const api = createApi(
    { code: 0, stdout: "", stderr: "" },
    calls,
    {},
    () => ({ payloads: [{ text: '{"actions":[{"action":"delete"}]}' }] }),
  );
  api.runtime.system.runCommandWithTimeout = (argv, options) => {
    calls.push({ argv, timeoutMs: options.timeoutMs });
    return {
      code: 0,
      stdout: JSON.stringify(
        argv.includes("prepare") ? prepared : { status: "failed" },
      ),
      stderr: "",
    };
  };
  let rejected = false;
  try {
    await __moonTest.runDailySynthesis(
      api,
      __moonTest.resolveSettings(api),
      learningConfig({}, { enabled: true, fallback_enabled: false }),
      Date.now(),
    );
  } catch {
    rejected = true;
  }
  assert(rejected);
  assert(calls.some((call) => call.argv.includes("fail")));
  assert(!calls.some((call) => call.argv.includes("apply")));
});

Deno.test("Astra inherits supported explicit effort and L1 distinguishes a question from a fact", () => {
  const api = createApi({ code: 0, stdout: "", stderr: "" }, [], {
    primaryModel: "openai/gpt-6-astra",
    primaryReasoning: "xhigh",
    fallbackModel: "openai/gpt-6-astra-fallback",
    fallbackReasoning: "max",
  });
  const base = __moonTest.resolveSettings(api);
  const settings = __moonTest.stageSettings(base, learningConfig(), "l1");
  assertEquals(settings.primaryReasoning, "xhigh");
  assertEquals(settings.fallbackReasoning, "max");
  const prompt = __moonTest.learningPrompt(
    { transcript: "User:\nDoes the service work?", completedAtMs: 1000 },
    [],
    settings,
  );
  assert(prompt.includes("An exploratory question does not establish a fact"));
  assert(
    __moonTest.evidenceSupportsContent(
      "When TLS fails, check the certificate.",
      "When TLS fails, check the certificate.",
    ),
  );
});

Deno.test({
  name:
    "Discord prompt admissions feed real SQLite L1 capture, private recall and daily L2 correction",
  ignore: !realMoonConfig,
  fn: async () => {
    assert(realMoonConfig);
    const home = `${realMoonConfig.home}/learning-${crypto.randomUUID()}`;
    const baseArgs = [
      "--home",
      home,
      "--database",
      `${home}/state/moon.sqlite`,
      "--dimensions",
      "64",
      "--json",
    ];
    const execute = async (
      argv: string[],
      options: { input?: string } = {},
    ) => {
      const child = new Deno.Command(argv[0], {
        args: argv.slice(1),
        stdin: "piped",
        stdout: "piped",
        stderr: "piped",
      }).spawn();
      const writer = child.stdin.getWriter();
      await writer.write(new TextEncoder().encode(options.input ?? ""));
      await writer.close();
      const output = await child.output();
      return {
        code: output.code,
        stdout: new TextDecoder().decode(output.stdout),
        stderr: new TextDecoder().decode(output.stderr),
      };
    };
    const cli = async (args: string[], input?: string) => {
      const result = await execute([
        realMoonConfig.binary,
        ...baseArgs,
        ...args,
      ], { input });
      assertEquals(result.code, 0);
      return JSON.parse(result.stdout);
    };
    await cli(["init"]);
    await cli(["config", "init"]);
    const oldQuote = "Remember: The release colour for Project Canary is blue.";
    const newQuote =
      "Actually, the release colour for Project Canary is violet.";
    const key = "project:canary:release-colour";
    const sol = "gpt-6.2-sol";
    const terra = "gpt-6.1-terra";
    const models = [
      {
        id: sol,
        api: "openai-chatgpt-responses",
        compat: { supportedReasoningEfforts: ["medium", "max"] },
      },
      {
        id: terra,
        api: "openai-chatgpt-responses",
        compat: { supportedReasoningEfforts: ["low", "max"] },
      },
    ];
    const config = await cli(["config", "show"]);
    for (const stage of ["l1", "l2"]) {
      Object.assign(config.learning[stage], {
        enabled: true,
        model: `openai/${sol}`,
        reasoning: stage === "l2" ? "max" : "medium",
        fallback_enabled: true,
        fallback_model: `openai/${terra}`,
        fallback_reasoning: stage === "l2" ? "max" : "low",
      });
    }
    const dispatches: unknown[] = [];
    const commits: unknown[] = [];
    let l1Runs = 0;
    let l2Runs = 0;
    let prepared: Record<string, unknown> | null = null;
    const api = createApi({ code: 0, stdout: "", stderr: "" }, [], {
      moonPath: realMoonConfig.binary,
      moonHome: home,
      dimensions: 64,
    }, (params) => {
      if (String(params.prompt).startsWith("As the OpenClaw main model")) {
        return modelRunner()(params);
      }
      const l2 = String(params.prompt).includes("L2 memory curator");
      if ((l2 ? l2Runs : l1Runs) === 1 && params.model === sol) {
        throw Object.assign(new Error("synthetic overload"), { status: 503 });
      }
      // The native model descriptor has no advertised efforts. OpenClaw only
      // projects a prepared capability matching this provider, model and owner.
      const capability = params.modelThinkingCapability as {
        provider: string;
        modelId: string;
        agentRuntime: string;
        compat: { supportedReasoningEfforts: string[] };
      } | undefined;
      const efforts = capability?.provider === params.provider &&
          capability?.modelId === params.model &&
          capability?.agentRuntime === "codex"
        ? capability.compat.supportedReasoningEfforts
        : undefined;
      const requested = String(params.thinkLevel);
      // Codex accepts low/medium on both fixture models. It omits max from
      // turn/start unless the selected model advertises that additional level.
      dispatches.push([
        params.model,
        efforts,
        requested === "max" && !efforts?.includes("max") ? null : requested,
      ]);
      if (l2) {
        l2Runs += 1;
        assert(prepared);
        const memories = prepared.memories as Array<Record<string, unknown>>;
        const evidence = prepared.evidence as Array<Record<string, unknown>>;
        const target = memories.find((memory) => memory.canonical_key === key);
        const primary = evidence[0].verified_sender === TEST_READERS[0];
        assert(
          evidence.every((item) =>
            item.verified_sender === evidence[0].verified_sender
          ),
        );
        const quote = primary ? newQuote : oldQuote;
        const source = evidence.find((item) =>
          String(item.content).includes(quote)
        );
        assert(target && source);
        return {
          payloads: [{
            text: JSON.stringify({
              actions: [{
                action: primary ? "supersede" : "confirm",
                canonical_key: key,
                kind: "fact",
                title: "Canary colour",
                content: primary
                  ? "The release colour for Project Canary is violet."
                  : target.content,
                importance: 0.9,
                confidence: 0.99,
                target_document_id: target.document_id,
                evidence: [{ session_id: source.session_id, quote }],
              }],
            }),
          }],
        };
      }
      l1Runs += 1;
      return {
        payloads: [{
          text: JSON.stringify(
            l1Runs !== 2
              ? {
                eligible: true,
                memories: [{
                  canonical_key: key,
                  kind: "fact",
                  content: "The release colour for Project Canary is blue.",
                  evidence_quote: oldQuote,
                  importance: 0.9,
                  confidence: 0.99,
                }],
              }
              : { eligible: false, memories: [] },
          ),
        }],
      };
    });
    Object.assign(api.config, {
      models: {
        providers: { openai: { agentRuntime: { id: "codex" }, models } },
      },
    });
    Object.assign(api.runtime, {
      modelConfig: {
        resolveModelRuntimePolicy: () => ({ policy: { id: "codex" } }),
      },
    });
    api.runtime.system.runCommandWithTimeout = async (argv, options) => {
      if (argv.includes("config") && argv.includes("show")) {
        return { code: 0, stdout: JSON.stringify(config), stderr: "" };
      }
      const result = await execute(argv, options);
      if (result.code === 0 && argv.includes("prepare")) {
        prepared = JSON.parse(result.stdout);
      }
      if (result.code === 0 && argv.includes("apply")) {
        const { status, metadata } = JSON.parse(result.stdout);
        commits.push([
          status,
          metadata.execution.requested.model,
          metadata.execution.requested.reasoning,
          metadata.execution.observed.reasoning,
        ]);
      }
      return result;
    };
    const engine = __moonTest.createMoonContextEngine(api);
    const group = [TEST_READERS[0], "discord:222222222222222222"];
    const room = "333333333333333333";
    const recall = __moonTest.createMoonPromptRecall(
      {
        ...api,
        config: {
          ...api.config,
          plugins: { slots: { contextEngine: "moon" } },
        },
      },
      { client: null, stopping: false },
      {
        access: () => Promise.resolve({ readers: group, owners: group }),
        human: () => Promise.resolve(false),
      },
    );
    for (const [index, quote] of [oldQuote, newQuote, oldQuote].entries()) {
      const time = Date.parse("2026-09-10T00:00:00Z") + index * 86_400_000;
      const params = acceptedParams([{
        role: "user",
        content: quote,
        timestamp: time,
      }, {
        role: "assistant",
        content: "Understood.",
        timestamp: time + 1000,
      }], `agent:main:discord:channel:${room}`);
      params.advancementKey = `l2-sqlite-${index}`;
      params.admission.idempotencyKey = `synthetic-turn-${index}`;
      const speaker = index === 2 ? group[1] : group[0];
      const ctx = {
        ...hookModel,
        agentId: params.admission.agentId,
        sessionId: params.sessionId,
        sessionKey: params.sessionKey,
        channel: "discord",
        trigger: "user",
        runId: `run-${index}`,
        accountId: "fixture",
        chatId: room,
        senderId: speaker.slice("discord:".length),
        assertMemoryAudienceCurrent() {},
        memoryAudience: {
          kind: "conversation",
          agentId: params.admission.agentId,
          sessionId: params.sessionId,
          sessionKey: params.sessionKey,
        },
      };
      // The host may acknowledge an unbound turn as a successful no-op.
      // Verify actual evidence, then prove the next prompt can recall it.
      if (index === 0) {
        const unverifiedId = "unverified-room-turn";
        const unavailable = await recall.prepare({
          currentUserMessage: quote,
          currentUserMessageId: unverifiedId,
        }, { ...ctx, assertMemoryAudienceCurrent: undefined });
        assert(unavailable?.prependContext.includes("could not verify"));
        const unbound = {
          ...params,
          advancementKey: "unverified-advancement",
          admission: { ...params.admission, idempotencyKey: unverifiedId },
        };
        assertEquals(await engine.commitTurn(unbound), { status: "committed" });
        assertEquals((await cli(["health"])).evidence_sessions, 0);
      }
      const contribution = await recall.prepare({
        currentUserMessage: quote,
        currentUserMessageId: params.admission.idempotencyKey,
      }, ctx);
      if (index === 1) {
        assert(contribution?.prependContext.includes("Project Canary is blue"));
        assert(contribution.prependContext.includes(group[0]));
      }
      assertEquals(await engine.commitTurn(params), { status: "committed" });
      assertEquals(await engine.commitTurn(params), { status: "duplicate" });
      assertEquals(l1Runs, index);
      await __moonTest.createLearningScheduler(api, undefined, {
        l1: true,
        l2: false,
      }).tick();
      assertEquals(l1Runs, index + 1);
    }
    const before = await cli(["health"]);
    assertEquals(before.evidence_sessions, 3);
    assertEquals(before.active_memories, 2);
    // All three messages have the same readers. The operator can
    // identify each speaker across restarts without exposing their wording.
    for (const [index, sender] of group.entries()) {
      const rows = await cli(["privacy", "by-sender", "--sender", sender]);
      assertEquals(rows.length, index === 0 ? 2 : 1);
      assertEquals(rows[0].reader_count, 2);
      assertEquals(
        rows[0].completed_at_ms,
        Date.parse("2026-09-10T00:00:00Z") + index * 2 * 86_400_000 + 1000,
      );
      assert(!JSON.stringify(rows).includes("Project Canary"));
    }
    const now = Date.parse("2026-09-13T19:00:00Z");
    assertEquals(
      (await __moonTest.runDailySynthesis(
        api,
        __moonTest.resolveSettings(api),
        config,
        now,
      )).batches,
      2,
    );
    await __moonTest.runDailySynthesis(
      api,
      __moonTest.resolveSettings(api),
      config,
      now,
    );
    assertEquals(l1Runs, 3);
    assertEquals(l2Runs, 2);
    assertEquals(dispatches, [
      [sol, ["medium", "max"], "medium"],
      [terra, ["low", "max"], "low"],
      [sol, ["medium", "max"], "medium"],
      [sol, ["medium", "max"], "max"],
      [terra, ["low", "max"], "max"],
    ]);
    assertEquals(commits, [
      ["committed", sol, "max", null],
      ["committed", terra, "max", null],
    ]);
    const status = await cli(["learning", "status"]);
    assertEquals(status.processed_evidence, 3);
    const packet = await cli([
      "context",
      "--query",
      "Project Canary release colour",
      "--audience-json",
      JSON.stringify(TEST_READERS),
      "--mode",
      "lexical",
    ]);
    assertEquals(packet.memories.length, 2);
    const bySpeaker = new Map(
      packet.memories.map((
        item: { source_speakers: string[]; content: string },
      ) => [item.source_speakers[0], item.content]),
    );
    assertEquals(
      bySpeaker.get(group[0]),
      "The release colour for Project Canary is violet.",
    );
    assertEquals(
      bySpeaker.get(group[1]),
      "The release colour for Project Canary is blue.",
    );
    await cli(["embed", "--provider", "hash"]);
    const health = await cli(["health"]);
    assertEquals(health.ok, true);
    assertEquals(health.evidence_sessions, 3);
    assertEquals(health.active_memories, 2);
    assertEquals(health.active_memory_vectors, 2);
    assertEquals(health.evidence_vectors, 0);
    engine.dispose();
  },
});

Deno.test("short corrections bind one complete verified quote to a fresh permanent fact", () => {
  const content = "海湾试验站每周三开放。";
  const turn = {
    userText: content,
    transcript: "User:\n" + content,
    verifiedSender: TEST_READERS[0],
    completedAtMs: 200,
  };
  const settings = {
    learningMaxMemories: 4,
    learningMinConfidence: 0.78,
    learningMinImportance: 0.55,
  };
  const target = {
    document_id: 13,
    canonical_key: "bay:open",
    kind: "fact",
    content: "The bay station is open on Mondays.",
    observed_at_ms: 50,
    last_confirmed_at_ms: 120,
  };
  const raw = { replace_id: 13, content, importance: 0.8, confidence: 0.95 };
  const batch = (
    memories: unknown[],
    overrides = {},
    active: unknown[] = [target],
  ) =>
    __moonTest.normalizeLearningBatch(
      { eligible: true, memories },
      { ...turn, ...overrides },
      settings,
      active,
      "primary",
    ).proposals;
  const [proposal] = batch([raw]);
  assertEquals(proposal.canonical_key, target.canonical_key);
  assertEquals(proposal.supersedes_document_id, 13);
  assertEquals(proposal.evidence_quote, content);
  assertEquals(proposal.content, content);
  assertEquals(proposal.kind, "fact");
  assertEquals(proposal.verbatim_replacement, true);
  for (
    const change of [
      { replace_id: "13" },
      { replace_id: 14 },
      { canonical_key: "bay:other" },
      { content: "海湾试验站每周四开放。" },
      { importance: 0.1 },
      { confidence: 0.4 },
      { confidence: 2 },
      { evidence_quote: content },
    ]
  ) {
    assertEquals(batch([{ ...raw, ...change }]), []);
  }
  for (
    const change of [{ verifiedSender: null }, { userText: undefined }, {
      completedAtMs: 110,
    }, { completedAtMs: 120 }]
  ) {
    assertEquals(batch([raw], change), []);
  }
  for (
    const active of [
      [],
      [target, target],
      [{ ...target, kind: "observation" }],
      [{ ...target, review_required: true }],
      [{ ...target, valid_until_ms: 500 }],
      [{ ...target, last_confirmed_at_ms: null, observed_at_ms: null }],
    ]
  ) {
    assertEquals(batch([raw], {}, active), []);
  }
  const full = {
    canonical_key: "bay:other",
    kind: "fact",
    content,
    evidence_quote: content,
    importance: 0.8,
    confidence: 0.95,
  };
  assertEquals(batch([full]).length, 1);
  assertEquals(batch([raw, full]), []);
  assertEquals(batch([{ ...full, supersedes_document_id: 13 }]), []);
  const decision = { ...target, kind: "decision", document_id: 14 };
  assert(
    !__moonTest.learningPrompt(turn, [decision], settings).includes(
      "replace_id",
    ),
  );
  const mixed = __moonTest.learningPrompt(turn, [decision, target], settings);
  assert(mixed.includes("allow replace_id: 13."));
  assertEquals(batch([{ ...raw, replace_id: 14 }], {}, [decision]), []);
  const [corrected] = batch(
    [{
      ...full,
      kind: "decision",
      canonical_key: decision.canonical_key,
      supersedes_document_id: 14,
    }],
    {},
    [decision],
  );
  assertEquals(corrected.kind, "decision");
  assertEquals(corrected.supersedes_document_id, 14);
  const prompt = __moonTest.learningPrompt(turn, [target], settings, true);
  assert(
    prompt.includes("Recency is never evidence") &&
      prompt.includes("replace_id"),
  );
});
