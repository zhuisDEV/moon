// Stock Gateway workload for fresh and reused bilingual sessions. Only the
// loopback provider sees these synthetic fixtures. Timings are local wall time.
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { isAbsolute, join, resolve } from "node:path";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import {
  PRIVATE_MARKER,
  PRIVATE_OWNER,
  PRIVATE_QUERY,
  PUBLIC_QUERY,
  PUBLIC_TEXT,
  seedVaultCorpus,
  WITHDRAWN_MARKER,
} from "./vault-probe-corpus.ts";
import { startVaultGateway, streamVaultTurn } from "./vault-probe-gateway.ts";

const [node, launcher, binary, countText = "8"] = Deno.args;
const rounds = Number(countText);
assert(
  [node, launcher, binary].every((v) =>
    typeof v === "string" && isAbsolute(v)
  ) && Number.isInteger(rounds) && rounds >= 1 && rounds <= 30,
  "Usage: vault-lookup-qualification.ts ABS_NODE ABS_OPENCLAW_MJS ABS_MOON [1..30 rounds]",
);
const model = "vault-lookup-fixture";
const zh = "铜环校准：北侧望远镜使用青色滤镜。";
const prime = "Retain this synthetic session sentinel: Jade Fern.";
type Case = {
  kind: "ordinary" | "lookup" | "abstain";
  language: "en" | "zh";
  question: string;
  query?: string;
  wording?: string;
  answer?: string;
};
const cases: Case[] = [
  {
    kind: "ordinary",
    language: "en",
    question: "What is six plus five?",
    answer: "Eleven.",
  },
  {
    kind: "ordinary",
    language: "zh",
    question: "三加四等于几？",
    answer: "等于七。",
  },
  {
    kind: "lookup",
    language: "en",
    question: "Find and cite the complete published lighthouse procedure.",
    query: PUBLIC_QUERY,
    wording: PUBLIC_TEXT,
  },
  {
    kind: "lookup",
    language: "zh",
    question: "请检索并引用已发布的铜环校准说明。",
    query: "铜环校准",
    wording: zh,
  },
  {
    kind: "abstain",
    language: "en",
    question: "Find the greenhouse specimen label in the public vault.",
    query: PRIVATE_QUERY,
    answer: "No published record.",
  },
  {
    kind: "abstain",
    language: "zh",
    question: "公开记录中有没有枯竹封箱说明？",
    query: "枯竹封箱",
    answer: "没有找到公开记录。",
  },
];
type Message = { role: string; content: unknown };
type Row = {
  kind: Case["kind"];
  language: Case["language"];
  session: "fresh" | "reused";
  busy: boolean;
  firstMs: number;
  finalMs: number;
  calls: number;
  tools: string[];
};
const root = await Deno.makeTempDir({ prefix: "moon-lookup-qualification-" });
const home = join(root, "vault");
const database = join(home, "state", "moon.sqlite");
let active: {
  test: Case;
  session: "fresh" | "reused";
  calls: number;
  tools: string[];
  ref?: string;
} | undefined;
const references = new Map<string, string>();
const release = Promise.withResolvers<void>();
let waiting = false,
  workerCalls = 0,
  workerTimedOut = false,
  primeCalls = 0,
  diagnostic = "";
const fixture = Deno.serve(
  { hostname: "127.0.0.1", port: 0, onListen() {} },
  async (req) => {
    if (
      req.method !== "POST" ||
      new URL(req.url).pathname !== "/v1/chat/completions"
    ) return new Response(null, { status: 404 });
    try {
      const body = await req.json();
      assert.equal(body.model, model);
      const msgs: Message[] = body.messages;
      const all = msgs.map((m) => textOf(m.content)).join("\n");
      const respond = (s: string) =>
        fixtureCompletion(model, { content: s }, body.stream === true);
      if (all.includes("Original evidence (JSON):\n")) {
        assert.equal(body.tools?.length ?? 0, 0);
        assert(all.includes("L1 relationship proposer"));
        workerCalls++;
        if (workerCalls === 1) {
          waiting = true;
          // A failed foreground run must still release the model fixture.
          const timeout = setTimeout(() => {
            workerTimedOut = true;
            release.resolve();
          }, 45000);
          try {
            await release.promise;
          } finally {
            clearTimeout(timeout);
            waiting = false;
          }
        }
        return respond('{"decision":"none","reason":"spurious_similarity"}');
      }
      assert(
        ![PRIVATE_MARKER, WITHDRAWN_MARKER, PRIVATE_OWNER].some((s) =>
          all.includes(s)
        ),
        "restricted original in foreground",
      );
      // The Gateway may append separate runtime-context messages in the user
      // role after the actual question, including between tool calls.
      const last = msgs.findLastIndex((m) =>
        m.role === "user" &&
        [prime, ...cases.map((c) => c.question)].some((q) =>
          textOf(m.content).includes(q)
        )
      );
      assert(last >= 0);
      const current = textOf(msgs[last].content);
      if (current.includes(prime)) {
        primeCalls++;
        return respond("Session primed.");
      }
      assert(
        active && current.includes(active.test.question),
        "unexpected foreground call",
      );
      active.calls++;
      const history = msgs.slice(0, last).some((m) =>
        m.role === "user" && textOf(m.content).includes(prime)
      );
      assert.equal(
        history,
        active.session === "reused",
        "host session reuse did not match declared test arm",
      );
      const results = msgs.slice(last + 1).filter((m) => m.role === "tool").map(
        (m) => JSON.parse(textOf(m.content)),
      );
      const c = active.test;
      const tool = (name: string, args: object) => {
        assert(
          body.tools.some((t: { function: { name: string } }) =>
            t.function.name === name
          ),
          "missing regular agent tool",
        );
        active!.tools.push(name);
        return fixtureCompletion(model, {
          tool_calls: [{
            index: 0,
            id: "call_" + name,
            type: "function",
            function: { name, arguments: JSON.stringify(args) },
          }],
        }, body.stream === true);
      };
      if (c.kind === "ordinary") {
        assert.equal(results.length, 0);
        return respond(c.answer!);
      }
      if (!results.length) return tool("moon_search", { query: c.query });
      if (c.kind === "abstain") {
        assert.equal(results.length, 1);
        assert.deepEqual(results[0], { records: [] });
        return respond(c.answer!);
      }
      if (results.length === 1) {
        const hit = results[0].records.find((r: { reference: string }) =>
          r.reference === references.get(c.query!)
        );
        assert(hit, "expected publication missing from search");
        active.ref = hit.reference;
        return tool("moon_read", { reference: hit.reference });
      }
      assert.equal(results.length, 2);
      const exact = results[1].record;
      assert.equal(exact.reference, active.ref);
      assert.equal(exact.text, c.wording);
      return respond(exact.text + " [" + exact.reference + "]");
    } catch (err) {
      diagnostic = err instanceof Error
        ? err.message
        : "invalid fixture request";
      return new Response(null, { status: 422 });
    }
  },
);
let gateway: Awaited<ReturnType<typeof startVaultGateway>> | undefined;
async function waitUntil(test: () => boolean, what: string) {
  const until = performance.now() + 30000;
  while (!test() && performance.now() < until && !diagnostic) {
    await new Promise((r) => setTimeout(r, 75));
  }
  assert(test(), what + ": " + diagnostic);
}
const rows: Row[] = [];
async function run(c: Case, session: Row["session"], busy = false) {
  assert(gateway);
  const user = crypto.randomUUID();
  if (session === "reused") {
    const p = await streamVaultTurn(gateway, user, prime);
    assert.equal(p.answer.trim(), "Session primed.");
  }
  active = { test: c, session, calls: 0, tools: [] };
  if (busy) {
    assert(waiting, "worker must be awaiting model during foreground dispatch");
  }
  const turn = await streamVaultTurn(gateway, user, c.question);
  const expected = c.kind === "lookup"
    ? c.wording + " [" + references.get(c.query!) + "]"
    : c.answer;
  assert.equal(turn.answer.trim(), expected);
  assert.equal(active.calls, { ordinary: 1, lookup: 3, abstain: 2 }[c.kind]);
  assert.deepEqual(
    active.tools,
    {
      ordinary: [],
      lookup: ["moon_search", "moon_read"],
      abstain: ["moon_search"],
    }[c.kind],
  );
  if (busy) {
    assert(
      waiting,
      "worker must still be awaiting its model after final delivery",
    );
  }
  rows.push({
    kind: c.kind,
    language: c.language,
    session,
    busy,
    firstMs: turn.firstMs,
    finalMs: turn.finalMs,
    calls: active.calls,
    tools: active.tools,
  });
  active = undefined;
}
function timing(group: Row[]) {
  const times = (k: "firstMs" | "finalMs") => {
    const a = group.map((r) => r[k]).sort((a, b) => a - b);
    return {
      p50_ms: Number(a[Math.ceil(.5 * a.length) - 1].toFixed(1)),
      p95_ms: Number(a[Math.ceil(.95 * a.length) - 1].toFixed(1)),
    };
  };
  return {
    turns: group.length,
    first_visible: times("firstMs"),
    final_delivery: times("finalMs"),
    model_calls: group.reduce((n, r) => n + r.calls, 0),
  };
}
try {
  const corpus = await seedVaultCorpus(binary, home);
  await corpus.moon([
    "privacy",
    "publish",
    "--actor",
    PRIVATE_OWNER,
    "--kind",
    "fact",
  ], zh);
  for (const c of cases.filter((c) => c.kind === "lookup")) {
    const r = await corpus.moon<
      { records: { reference: string; excerpt: string }[] }
    >(["vault", "search"], c.query!);
    const expected = r.records.find((x) => x.excerpt === c.wording);
    assert(expected, "fixture oracle failed to find original");
    references.set(c.query!, expected.reference);
  }
  await Deno.writeTextFile(
    join(home, "moon.toml"),
    '[learning.l1]\nenabled=true\nmodel="fixture/' + model +
      '"\ntimeout_ms=90000\nfallback_enabled=false\n[learning.l2]\nenabled=false\n[learning.weekly]\nenabled=false\n',
  );
  gateway = await startVaultGateway({
    root: join(root, "profile"),
    node,
    launcher,
    config: {
      gateway: { http: { endpoints: { chatCompletions: { enabled: true } } } },
      agents: {
        defaults: {
          model: { primary: "fixture/" + model, fallbacks: [] },
          memorySearch: { enabled: false },
        },
      },
      models: fixtureModels(
        "http://127.0.0.1:" + fixture.addr.port + "/v1",
        model,
      ),
      plugins: {
        allow: ["openai", "moon"],
        load: { paths: [resolve("assets/openclaw-plugin")] },
        slots: { contextEngine: "legacy", memory: "none" },
        entries: {
          moon: {
            enabled: true,
            config: {
              moonHome: home,
              moonPath: binary,
              learningEnabled: true,
              embeddingEnabled: false,
              mode: "lexical",
            },
          },
        },
      },
      tools: { profile: "messaging" },
    },
  });
  await waitUntil(() => waiting, "L1 call missing");
  await run(cases[0], "fresh", true);
  await run(cases[3], "reused", true);
  release.resolve();
  const db = new DatabaseSync(database, { readOnly: true });
  try {
    await waitUntil(
      () =>
        Number(
          db.prepare(
            "SELECT count(*) n FROM relationship_receipts WHERE outcome='dismissed'",
          ).get()!.n,
        ) > 0,
      "L1 decision did not commit",
    );
  } finally {
    db.close();
  }
  for (let i = 0; i < rounds; i++) {
    for (let j = 0; j < cases.length; j++) {
      const c = cases[(i + j) % cases.length];
      for (
        const session of ((i + j) % 2 === 0
          ? ["fresh", "reused"]
          : ["reused", "fresh"]) as Row["session"][]
      ) {
        await run(c, session);
      }
    }
  }
  assert(!diagnostic && !workerTimedOut);
  const measured = rows.filter((r) => !r.busy);
  const summary = Object.fromEntries(
    ["ordinary", "lookup", "abstain"].map(
      (kind) => [kind, timing(measured.filter((r) => r.kind === kind))],
    ),
  );
  const per_case = cases.flatMap((c) =>
    (["fresh", "reused"] as const).map((session) => ({
      kind: c.kind,
      language: c.language,
      session,
      ...timing(
        measured.filter((r) =>
          r.kind === c.kind && r.language === c.language &&
          r.session === session
        ),
      ),
    }))
  );
  console.log(
    JSON.stringify({
      host: gateway.version,
      provider: "scripted loopback",
      context_engine: "legacy",
      rounds,
      warm_session_proof:
        "provider observed earlier user sentinel on same Gateway user key",
      summary,
      per_case,
      evidence_backed: rows.filter((r) => r.kind === "lookup").length,
      correct_abstentions: rows.filter((r) => r.kind === "abstain").length,
      tool_use_misses: 0,
      maintenance: {
        model_calls: workerCalls,
        receipt: "dismissed",
        overlapping_turns: rows.filter((r) => r.busy),
      },
      session_prime_model_calls: primeCalls,
      ordinary_and_explicit_measurements: measured,
    }),
  );
} catch (err) {
  if (diagnostic) {
    throw new Error("Local model qualification failed: " + diagnostic);
  }
  throw err;
} finally {
  release.resolve();
  await gateway?.stop();
  await fixture.shutdown();
  await Deno.remove(root, { recursive: true });
}
