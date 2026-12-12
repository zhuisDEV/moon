import assert from "node:assert/strict";
import { __moonTest } from "./index.js";

const config = {
  learning: {
    l1: { enabled: true, model: "fixture/fast", fallback_enabled: false },
    l2: {
      enabled: true,
      model: "fixture/nightly",
      reasoning: "high",
      fallback_enabled: false,
      daily_at: "02:30",
      timezone: "Australia/Sydney",
      max_batches_per_day: 4,
    },
  },
};
const original = (reference: string, quote: string, attribution: string) => ({
  reference,
  quote,
  attribution,
});
const left = {
  doc_id: 11,
  revision: "a".repeat(64),
  scope: "project:fixture",
  kind: "claim",
  text: "The catalogue attributes a seven-year cycle to Rowan.",
  originals: [
    original(
      "catalogue:r3",
      'Rowan wrote "The comet returns every seven years."',
      "catalogue",
    ),
  ],
};
const right = {
  doc_id: 12,
  revision: "b".repeat(64),
  scope: "project:fixture",
  kind: "claim",
  text: "The ledger attributes an eight-year cycle to Blair.",
  originals: [
    original(
      "ledger:r7",
      'Blair wrote "The comet returns every eight years."',
      "ledger",
    ),
  ],
};
const packet = {
  status: "prepared",
  phase: "propose",
  job_id: 1,
  lease_token: "secret-worker-lease",
  left,
  right,
};
const contradiction = {
  decision: "link",
  reason: "conflicting",
  direction: "right_to_left",
  kind: "contradicts",
  basis: "inferred",
  left_reference: "catalogue:r3",
  left_quote: left.originals[0].quote,
  right_reference: "ledger:r7",
  right_quote: right.originals[0].quote,
};
const hash = "d".repeat(64);

type Invocation = {
  prompt: string;
  sessionId: string;
  sessionKey: string;
  sessionPersistence: string;
  toolsAllow: string[];
  disableTools: boolean;
  disableMessageTool: boolean;
  model: string;
  thinkLevel: string;
  abortSignal: AbortSignal;
};
type Command = { args: string[]; input?: string; signal?: AbortSignal };
function setup(
  prepare: (call: Command) => unknown,
  answer: (call: Invocation) => unknown,
  apply = (_call: Command) => ({ status: "queued" }),
) {
  const models: Invocation[] = [];
  const commands: Command[] = [];
  const api = {
    config: { plugins: { slots: { contextEngine: "legacy" } } },
    pluginConfig: {
      moonHome: "/tmp/synthetic-relationship-home",
      learningEnabled: true,
      embeddingEnabled: false,
    },
    runtime: {
      system: {
        runCommandWithTimeout(
          args: string[],
          options: { input?: string; signal?: AbortSignal },
        ) {
          const cmd = { args, input: options.input, signal: options.signal };
          commands.push(cmd);
          assert(args.includes("/tmp/synthetic-relationship-home"));
          const result = args.includes("link-prepare")
            ? prepare(cmd)
            : args.includes("link-fail")
            ? { status: "retry" }
            : apply(cmd);
          return { code: 0, stdout: JSON.stringify(result), stderr: "" };
        },
      },
      agent: {
        async runEmbeddedAgent(invocation: Invocation) {
          models.push(invocation);
          const response = await answer(invocation);
          return { payloads: [{ text: JSON.stringify(response) }] };
        },
      },
    },
  };
  const run = (stage: string, time: number, signal?: AbortSignal) =>
    __moonTest.runLinkReview(
      api,
      __moonTest.resolveSettings(api),
      config,
      stage,
      time,
      signal,
    );
  return { run, models, commands, api };
}

Deno.test("nightly relationships review the saved proposal independently against attributed originals", async () => {
  let proposed: unknown, reviewed: unknown;
  const review = setup(
    () =>
      proposed
        ? {
          ...packet,
          phase: "review",
          proposal: proposed,
          proposal_hash: hash,
          lease_token: "second-secret-lease",
        }
        : packet,
    (call) => {
      assert.equal(call.sessionPersistence, "detached");
      assert.deepEqual(call.toolsAllow, []);
      assert(call.disableTools && call.disableMessageTool);
      assert.equal(call.model, "nightly");
      assert.equal(call.thinkLevel, "high");
      for (
        const concept of [
          "Third-party",
          "inference",
          "correction",
          "similar",
          "disagreement",
          "same original",
        ]
      ) assert(call.prompt.includes(concept));
      const evidence = JSON.parse(
        call.prompt.split("Original evidence (JSON):\n")[1],
      );
      assert.deepEqual(
        [evidence.left, evidence.right],
        [left, right].map(({ kind, text, originals }) => ({
          kind,
          text,
          originals,
        })),
      );
      assert(
        !call.prompt.includes(left.scope) &&
          !call.prompt.includes(left.revision),
      );
      assert(
        !call.prompt.includes("none|defer") &&
          !call.prompt.includes("accept|reject|defer"),
      );
      assert(
        !call.prompt.includes("secret-worker-lease") &&
          !call.prompt.includes("second-secret-lease"),
      );
      if (!evidence.proposal) return contradiction;
      assert(call.prompt.includes("independent L2 relationship reviewer"));
      assert(call.prompt.includes("decision reject."));
      assert(!call.prompt.includes("decision none."));
      assert.deepEqual(evidence.proposal, proposed);
      assert.equal(evidence.proposal_hash, hash);
      return { decision: "accept", reason: "conflicting" };
    },
    (call) => {
      if (call.args.includes("link-propose")) {
        proposed = JSON.parse(call.input!);
        return { status: "queued" };
      }
      assert(call.args.includes("link-review"));
      assert(call.args.includes("second-secret-lease"));
      reviewed = JSON.parse(call.input!);
      return { status: "linked" };
    },
  );
  await review.run("l2", Date.parse("2026-12-10T04:30:00Z"));
  assert.deepEqual(proposed, contradiction);
  assert.deepEqual(reviewed, {
    decision: "accept",
    reason: "conflicting",
    proposal_hash: hash,
  });
  assert.equal(review.models.length, 2);
  assert.notEqual(review.models[0].sessionId, review.models[1].sessionId);
  assert.notEqual(review.models[0].sessionKey, review.models[1].sessionKey);
});

Deno.test("L1 performs bounded background work and forwards a deferral for nightly review", async () => {
  const worker = setup(() => packet, (call) => {
    assert.equal(call.model, "fast");
    assert(call.prompt.includes("Defer ambiguous attribution"));
    return { decision: "defer", reason: "attribution" };
  });
  await worker.run("l1", 0);
  assert.equal(worker.models.length, 1);
  assert.equal(worker.commands.length, 2);
  assert(!worker.commands[0].args.includes("--occurrence"));
  assert.deepEqual(JSON.parse(worker.commands[1].input!), {
    decision: "defer",
    reason: "attribution",
  });
});

Deno.test("an idle or repeated civil night never starts a model in the adapter", async () => {
  const prepare = (call: Command) => {
    const value = (key: string) => call.args[call.args.indexOf(key) + 1];
    assert.equal(value("--limit"), "4");
    assert.equal(value("--occurrence"), "2026-04-05");
    const cutoff = new Date(Number(value("--before-ms"))).toISOString();
    assert.equal(cutoff, "2026-04-04T16:30:00.000Z");
    return { status: "idle" };
  };
  // Sydney repeats 02:30 on this date. Reopened workers agree on the
  // occurrence and cutoff after the repeated scheduled time.
  for (const time of ["2026-04-04T16:35:00Z", "2026-04-05T06:00:00Z"]) {
    const worker = setup(prepare, () => assert.fail("idle model call"));
    await worker.run("l2", Date.parse(time));
    assert.equal(worker.commands.length, 1);
    assert.equal(worker.models.length, 0);
  }
});

Deno.test("relationships reject cross-scope packets, forged quotes, and arbitrary dispositions before apply", async () => {
  for (
    const [prepare, answer, calls] of [
      [{ ...packet, right: { ...right, scope: "private:other" } }, {}, 0],
      [packet, { ...contradiction, left_quote: right.originals[0].quote }, 1],
      [packet, { decision: "none", reason: "provider text" }, 1],
      [packet, {
        decision: "none",
        reason: "spurious_similarity",
        evidence: "invented",
      }, 1],
      [
        {
          ...packet,
          phase: "review",
          proposal: contradiction,
          proposal_hash: hash,
        },
        { decision: "accept", reason: "conflicting", kind: "related" },
        1,
      ],
    ] as const
  ) {
    const worker = setup(() => prepare, () => answer);
    await assert.rejects(() => worker.run("l2", Date.now()));
    assert.equal(worker.models.length, calls);
    assert.equal(worker.commands.length, 2);
    assert(worker.commands[1].args.includes("link-fail"));
    assert(worker.commands[1].args.includes(packet.lease_token));
  }
});

Deno.test("cancelling relationship inference releases only the owned attempt and sends no decision", async () => {
  const controller = new AbortController();
  const worker = setup(() => packet, (call) => {
    assert.equal(call.abortSignal, controller.signal);
    controller.abort();
    return { decision: "none", reason: "same_origin" };
  });
  await assert.rejects(() => worker.run("l1", 0, controller.signal));
  assert.deepEqual(
    worker.commands.map((c) => c.args[c.args.indexOf("learning") + 1]),
    ["link-prepare", "link-fail"],
  );
  assert.equal(worker.commands[1].signal, undefined);
});

Deno.test("configuring only nightly L2 also discovers untriaged pairs", async () => {
  const worker = setup(
    () => ({ status: "idle" }),
    () => assert.fail("idle model call"),
  );
  const nightlyOnly = {
    learning: { ...config.learning, l1: { enabled: false } },
  };
  const base = __moonTest.resolveSettings(worker.api);
  await __moonTest.runLinkReview(
    worker.api,
    base,
    nightlyOnly,
    "l1",
    Date.now(),
  );
  assert.equal(worker.commands.length, 0);
  await __moonTest.runLinkReview(
    worker.api,
    base,
    nightlyOnly,
    "l2",
    Date.now(),
  );
  assert.equal(worker.commands.length, 1);
  assert(worker.commands[0].args.includes("--l2-only"));
});

Deno.test("stopping during knowledge preparation cancels quietly and a genuine command failure remains visible", async () => {
  for (const shutdown of [true, false]) {
    const entered = Promise.withResolvers<void>();
    const errors: string[] = [];
    const api = {
      config: { plugins: { slots: { contextEngine: "legacy" } } },
      pluginConfig: {
        moonHome: "/tmp/fixture-knowledge-stop",
        learningEnabled: true,
        embeddingEnabled: false,
      },
      logger: { error: (message: string) => errors.push(message) },
      runtime: {
        system: {
          async runCommandWithTimeout(
            argv: string[],
            options: { signal: AbortSignal },
          ) {
            if (argv.includes("knowledge-prepare")) {
              entered.resolve();
              if (shutdown) {
                await new Promise<void>((resolve) =>
                  options.signal.addEventListener("abort", () => resolve(), {
                    once: true,
                  })
                );
              }
              throw new Error("fixture command failure");
            }
            const output = argv.includes("config")
              ? config
              : { status: "idle" };
            return { code: 0, stdout: JSON.stringify(output), stderr: "" };
          },
        },
      },
    };
    const stages = { l1: false, l2: false, relationships: true };
    const scheduler = __moonTest.createLearningScheduler(
      api,
      undefined,
      stages,
    );
    const pending = scheduler.tick();
    await entered.promise;
    if (shutdown) await scheduler.stop();
    await pending;
    assert.deepEqual(
      errors,
      shutdown
        ? []
        : ["moon knowledge review degraded phase=prepare code=command_failed"],
    );
    await scheduler.stop();
  }
});

Deno.test("a reviewed, single-origin pair binds subject spans to the full leased originals", () => {
  const endpoint = (doc_id: number, text: string) => ({
    doc_id,
    scope: "private:speaker:test",
    kind: "memory",
    text,
    originals: [{
      ...original("source:" + doc_id, text, "admitted_human"),
      context: text,
      origin: "event:" + doc_id,
    }],
  });
  const p = {
    ...packet,
    left: endpoint(1, "Wharf Seven now houses the survey office."),
    right: endpoint(2, "七号码头的值班时间是周五。"),
  };
  const choice = {
    decision: "related",
    reason: "evidence_supports",
    left_subject: "Wharf Seven",
    right_subject: "七号码头",
  };
  const parse = (
    input: unknown,
    q: unknown = p,
    review = false,
    enabled = true,
  ) => __moonTest.linkProposal(JSON.stringify(input), q, review, enabled);
  const prompt = __moonTest.linkPrompt(p, "l1", true);
  assert(
    prompt.includes("left_subject") && !prompt.includes(p.lease_token) &&
      !prompt.includes(p.left.scope),
  );
  assert(!__moonTest.linkPrompt(p, "l1").includes("left_subject"));
  const candidate = parse(choice);
  assert.deepEqual(candidate, {
    decision: "link",
    kind: "related",
    direction: "left_to_right",
    basis: "explicit",
    reason: "evidence_supports",
    left_reference: "source:1",
    right_reference: "source:2",
    left_quote: p.left.text,
    right_quote: p.right.text,
  });
  for (
    const change of [
      { left_subject: "Wharf Six" },
      { right_subject: "码头值班" },
      { left_subject: "." },
      { left_subject: 1 },
      { right_subject: null },
      { left_reference: "invented" },
      { reason: "qualified" },
      { direction: "right_to_left" },
    ]
  ) assert.throws(() => parse({ ...choice, ...change }));
  assert.throws(() => parse(choice, p, false, false));
  const o = p.right.originals[0];
  for (
    const change of [
      { scope: "private:speaker:other" },
      { kind: "claim" },
      { doc_id: p.left.doc_id },
      { originals: [o, o] },
      { originals: [{ ...o, context: "Quotation: " + o.quote }] },
      { originals: [{ ...o, attribution: "author" }] },
      { originals: [{ ...o, origin: p.left.originals[0].origin }] },
    ]
  ) {
    assert.throws(() =>
      parse(choice, { ...p, right: { ...p.right, ...change } })
    );
  }
  const pub = {
    ...p,
    left: { ...p.left, scope: "public" },
    right: { ...p.right, scope: "public" },
  };
  assert.throws(() => parse(choice, pub));
  const reviewed = {
    ...p,
    phase: "review",
    proposal: candidate,
    proposal_hash: hash,
  };
  const reviewPrompt = __moonTest.linkPrompt(reviewed, "l2", true);
  assert(
    reviewPrompt.includes(hash) && reviewPrompt.includes("independent") &&
      reviewPrompt.includes(JSON.stringify(candidate)),
  );
  assert.throws(() => parse(choice, reviewed, true));
  assert.throws(() =>
    parse(
      { decision: "accept", reason: "evidence_supports", proposal_hash: hash },
      reviewed,
      true,
    )
  );
  assert.equal(
    parse({ decision: "accept", reason: "evidence_supports" }, reviewed, true)
      .decision,
    "accept",
  );
});
