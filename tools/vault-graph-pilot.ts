// Bilingual private-vault qualification on the installed stock Gateway.
// An optional operator-supplied, offline, single-prompt executable replaces
// the scripted replies. No ambient environment, credentials or model fallback.
import assert from "node:assert/strict";
import { __moonTest as t } from "../assets/openclaw-plugin/index.js";
import { isAbsolute, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  captureTurns,
  facts,
  workerModel as model,
} from "./vault-intake-probe.ts";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import { startVaultGateway } from "./vault-probe-gateway.ts";

const [node, launcher, binary, driver] = Deno.args;
if (![3, 4].includes(Deno.args.length) || !Deno.args.every(isAbsolute)) {
  throw Error(
    "Usage: vault-graph-pilot.ts ABS_NODE ABS_OPENCLAW_MJS ABS_MOON [ABS_OFFLINE_DRIVER]",
  );
}
const root = await Deno.makeTempDir({ prefix: "moon-graph-pilot-" });
const home = join(root, "vault"), database = join(home, "state", "moon.sqlite");
const calls: { stage: string; ms: number; fenced: boolean }[] = [];
async function run(program: string, args: string[], input: string) {
  const child = new Deno.Command(program, {
    args,
    cwd: root,
    clearEnv: true,
    stdin: "piped",
    stdout: "piped",
    stderr: "null",
    signal: AbortSignal.timeout(150000),
  }).spawn();
  const writer = child.stdin.getWriter();
  await writer.write(new TextEncoder().encode(input));
  await writer.close();
  const r = await child.output();
  assert(
    r.success && r.stdout.length < 131072,
    "Isolated command failed or exceeded the output budget",
  );
  return new TextDecoder().decode(r.stdout).trim();
}
async function cli(args: string[], input: string) {
  return JSON.parse(
    await run(binary, [
      "--home",
      home,
      "--database",
      database,
      "--dimensions",
      "64",
      "--json",
      ...args,
    ], input),
  );
}
type Hit = {
  document_id: number;
  content: string;
  citations: unknown[];
  previous: unknown[];
  matched_queries: number[];
  via?: { anchor_id: number; basis: string; kind: string };
};
async function retrieve(audience: string[], text = "ZX91") {
  const start = performance.now();
  const packet = await cli([
    "recall-candidates",
    "--audience-json",
    JSON.stringify(audience),
    "--mode",
    "lexical",
  ], JSON.stringify([{ text, temporal: false }]));
  const hits: Hit[] = packet.candidates;
  assert(
    packet.packet_chars <= 3500 &&
      hits.every((hit) => !hit.citations.length && !hit.previous.length),
  );
  return { hits, ms: Math.round((performance.now() - start) * 10) / 10 };
}
async function infer(stage: string, prompt: string) {
  const start = performance.now();
  const output = await run(driver, [], prompt);
  // Only drop a single outer Markdown fence. No JSON repair or rewriting.
  const wrapped = /^```(?:json)?\s*\n([\s\S]*?)\n```$/i.exec(output);
  calls.push({
    stage,
    ms: Math.round(performance.now() - start),
    fenced: !!wrapped,
  });
  return wrapped?.[1] ?? output;
}
async function answer(stage: string, hits: Hit[]) {
  const result = await infer(
    stage,
    [
      "Answer only from the records. When the month is missing, answer Unknown. Otherwise return only the English month name.",
      "In which month is the marker used by the ZX91 survey inspected?",
      JSON.stringify(hits.map((hit) => hit.content)),
    ].join("\n"),
  );
  return result.toLowerCase().replace(/[.。]$/, "");
}
// Prompt-only controls use the same validators and cannot write a record.
// Exercise a false friend and a correction independently of the positive pair.
async function controls() {
  const endpoint = (id: number, text: string) => ({
    doc_id: id,
    scope: "private:speaker:fixture",
    kind: "memory",
    text,
    originals: [{
      reference: "moon:citation:" + id,
      origin: "moon:admission:" + id,
      attribution: "admitted_human",
      recorded_at_ms: 1700000000000 + id,
      context: text,
      quote: text,
    }],
  });
  const pair = {
    phase: "propose",
    left: endpoint(1, facts[0]),
    right: endpoint(
      2,
      "小说《象牙校准标记》描述了飞行员的童年，与测量项目无关。",
    ),
  };
  const result = await infer("decoy", t.linkPrompt(pair, "l1", true));
  let decoy = "invalid", review = "not_requested";
  try {
    const proposal = t.linkProposal(result, pair, false, true);
    decoy = proposal.decision;
    if (decoy === "link") {
      // Prompt-only control. A synthetic digest stands in for the storage
      // receipt here. The positive path below checks the real database receipt.
      const candidate = {
        ...pair,
        phase: "review",
        proposal,
        proposal_hash: "a".repeat(64),
      };
      review = "invalid";
      const judgement = await infer(
        "decoy_review",
        t.linkPrompt(candidate, "l2", true),
      );
      review = t.linkProposal(judgement, candidate, true, true).decision;
    }
  } catch { /* Invalid output does not count as a rejection. */ }
  const text = "更正：象牙校准标记的年度复检时间已从七月改为九月。";
  const turn = {
    verifiedSender: "openclaw:fixture",
    userText: text,
    transcript: "User:\n" + text,
    completedAtMs: 1700000000003,
  };
  const current = {
    document_id: 2,
    kind: "fact",
    canonical_key: "marker:inspection-month",
    content: facts[1],
    observed_at_ms: 1700000000002,
  };
  const settings = {
    learningMaxMemories: 4,
    learningMinConfidence: 0.78,
    learningMinImportance: 0.55,
  };
  const output = await infer(
    "correction",
    t.learningPrompt(turn, [current], settings),
  );
  let correction = false;
  try {
    const raw = JSON.parse(output);
    if (raw.eligible === true && raw.memories?.length === 1) {
      const proposal = t.normalizeProposal(raw.memories[0], turn, settings, [
        current,
      ]);
      correction = proposal?.supersedesDocumentId === current.document_id &&
        proposal.canonicalKey === current.canonical_key &&
        proposal.content.includes("九月");
    }
  } catch { /* A malformed correction is a miss. */ }
  return { decoy, review, correction };
}

async function pilot() {
  const intake = await captureTurns(
    node,
    await Deno.realPath(launcher),
    binary,
    root,
  );
  const db = new DatabaseSync(database, { readOnly: true });
  const principal = db.prepare("SELECT sender FROM privacy_admissions LIMIT 1")
    .get()?.sender;
  assert(typeof principal === "string");
  const owner = principal;
  const seen = new Set<string>();
  const extracts: {
    stage: string;
    verbatim: boolean;
    exact_quote: boolean;
    key_valid: boolean;
  }[] = [];
  let direct: Awaited<ReturnType<typeof retrieve>> | undefined;
  const nonce = "/" + crypto.randomUUID() + "/v1";
  let rejected = 0;
  async function complete(text: string) {
    const link = text.includes("Original evidence (JSON):\n");
    const reviewing = text.includes("independent L2 relationship reviewer");
    const marker = reviewing
      ? "You are Moon's independent L2 relationship reviewer"
      : link
      ? "You are Moon's L1 relationship proposer"
      : "You are Moon's L1 memory curator";
    const start = text.indexOf(marker);
    const boundary = link
      ? "Original evidence (JSON):\n"
      : "Completed turn:\nUser:\n";
    const last = text.indexOf(boundary, start);
    assert(start >= 0 && last > start);
    const raw = text.slice(last + boundary.length).split("\n")[0];
    const prompt = text.slice(start, last) + boundary + raw;
    const index = facts.indexOf(raw);
    const stage = reviewing
      ? "review"
      : link
      ? "link"
      : index === 0
      ? "english"
      : "chinese";
    assert((link || index >= 0) && !seen.has(stage));
    seen.add(stage);
    if (link) {
      const evidence = JSON.parse(raw);
      const left = evidence.left.originals[0],
        right = evidence.right.originals[0];
      assert(
        [left, right].every((r) =>
          facts.some((fact) => fact.includes(r.quote))
        ),
      );
      if (reviewing) {
        assert(
          seen.has("link") && evidence.proposal?.kind === "related" &&
            /^[0-9a-f]{64}$/.test(evidence.proposal_hash),
        );
        assert.equal(
          (await retrieve([owner])).hits.length,
          1,
          "A pending link became visible",
        );
        return driver
          ? infer(stage, prompt)
          : JSON.stringify({ decision: "accept", reason: "evidence_supports" });
      }
      direct = await retrieve([owner]);
      if (driver) return infer(stage, prompt);
      return JSON.stringify({
        decision: "link",
        kind: "related",
        basis: "explicit",
        direction: "left_to_right",
        reason: "evidence_supports",
        left_reference: left.reference,
        left_quote: left.quote,
        right_reference: right.reference,
        right_quote: right.quote,
      });
    }
    if (driver) {
      const result = await infer(stage, prompt);
      try {
        const first = JSON.parse(result)?.memories?.[0];
        extracts.push({
          stage,
          verbatim: first?.content === raw,
          exact_quote: first?.evidence_quote === raw,
          key_valid: /^[A-Za-z0-9._:/-]{2,256}$/.test(
            first?.canonical_key ?? "",
          ),
        });
      } catch { /* Leave parsing and acceptance to Moon. */ }
      return result;
    }
    return JSON.stringify({
      eligible: true,
      memories: [{
        canonical_key: "fixture:" + stage,
        kind: "fact",
        content: raw,
        evidence_quote: raw,
        importance: 0.9,
        confidence: 0.99,
        supersedes_document_id: null,
      }],
    });
  }
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async (req) => {
      if (
        req.method !== "POST" ||
        new URL(req.url).pathname !== nonce + "/chat/completions"
      ) return new Response(null, { status: 404 });
      try {
        const body = await req.json();
        assert(body.model === model && !body.tools?.length);
        const text = body.messages.map((m: { content: unknown }) =>
          textOf(m.content)
        ).join("\n");
        return fixtureCompletion(
          model,
          { content: await complete(text) },
          body.stream === true,
        );
      } catch {
        rejected++;
        return new Response(null, { status: 400 });
      }
    },
  );
  let gateway: Awaited<ReturnType<typeof startVaultGateway>> | undefined;
  const state = () => ({
    jobs: db.prepare(
      "SELECT status,attempts FROM l1_intake_jobs ORDER BY evidence_id",
    ).all(),
    pairs: db.prepare(
      "SELECT state,l1_attempts,lease_token IS NOT NULL AS leased FROM relationship_jobs",
    ).all(),
    memories: db.prepare("SELECT count(*) AS n FROM memory_items").get()?.n,
  });
  try {
    const configPath = join(home, "moon.toml");
    const config = (await Deno.readTextFile(configPath)).replace(
      "[learning.l1]",
      "[learning.l1]\nrequire_link_review=true",
    )
      .replace(
        "[learning.l2]\nenabled=false",
        '[learning.l2]\nenabled=true\nmodel="fixture/' + model +
          '"\nreasoning="off"\ntimeout_ms=180000\nfallback_enabled=false\ntimezone="UTC"',
      );
    const schedule = (time: string) =>
      Deno.writeTextFile(configPath, config + 'daily_at="' + time + '"\n');
    await schedule("00:00");
    const activeLauncher = await Deno.realPath(launcher);
    const startWorker = (name: string) =>
      startVaultGateway({
        root: join(root, name),
        readyTimeoutMs: 180_000,
        node,
        launcher: activeLauncher,
        config: {
          agents: {
            defaults: {
              model: { primary: "fixture/" + model, fallbacks: [] },
              memorySearch: { enabled: false },
            },
          },
          tools: { profile: "messaging" },
          models: fixtureModels(
            "http://127.0.0.1:" + server.addr.port + nonce,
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
                  moonPath: binary,
                  moonHome: home,
                  dimensions: 64,
                  mode: "lexical",
                  learningEnabled: true,
                  embeddingEnabled: false,
                },
              },
            },
          },
        },
      });
    gateway = await startWorker("worker");
    const deadline = Date.now() + (driver ? 540000 : 45000);
    let idle = 0;
    while (Date.now() < deadline && !rejected) {
      const { jobs, pairs, memories } = state();
      if (jobs.some((j) => j.status === "pending" && Number(j.attempts) > 0)) {
        break;
      }
      if (jobs.every((j) => j.status === "committed")) {
        if (
          memories !== 2 ||
          pairs.some((p) =>
            p.state !== "l1" || (!p.leased && Number(p.l1_attempts) > 0)
          )
        ) break;
        if (!pairs.length && ++idle > 100) break;
      }
      await new Promise((r) => setTimeout(r, 200));
    }
    await gateway.stop();
    gateway = undefined;
    const waiting = state().pairs;
    if (waiting.length === 1 && waiting[0].state === "review") {
      // Exercise the real local-date cutoff instead of changing job timestamps.
      const cutoff = (Math.floor(Date.now() / 60000) + 1) * 60000;
      await schedule(new Date(cutoff).toISOString().slice(11, 16));
      await new Promise((r) =>
        setTimeout(r, Math.max(0, cutoff - Date.now() + 25))
      );
      gateway = await startWorker("reviewer");
      const until = Date.now() + (driver ? 180000 : 45000);
      while (Date.now() < until && !rejected) {
        const job = state().pairs[0];
        if (job?.state !== "review" || (seen.has("review") && !job.leased)) {
          break;
        }
        await new Promise((r) => setTimeout(r, 200));
      }
      await gateway.stop();
      gateway = undefined;
    }
    const summary = state();
    const graph = await retrieve([owner]);
    const reverse = await retrieve([owner], "复检");
    const saw = (hits: Hit[]) => hits.some((h) => /七月|July/i.test(h.content));
    const pair = (hits: Hit[]) =>
      hits.length === 2 && hits[0].matched_queries.length > 0 &&
      !hits[1].matched_queries.length &&
      hits[1].via?.anchor_id === hits[0].document_id &&
      hits[1].via.basis === "explicit" && hits[1].via.kind === "related";
    for (const term of ["ZX91", "复检"]) {
      for (
        const audience of [[], ["openclaw:other"], [owner, "openclaw:other"]]
      ) {
        assert.equal(
          (await retrieve(audience, term)).hits.length,
          0,
          "Private disclosure",
        );
      }
      assert.equal(
        (await cli(["vault", "search"], term)).records.length,
        0,
        "Public disclosure",
      );
    }
    const answers = driver && direct
      ? {
        direct_abstains:
          (await answer("direct_answer", direct.hits)) === "unknown",
        graph_correct: (await answer("graph_answer", graph.hits)) === "july",
      }
      : undefined;
    const checks = driver ? await controls() : undefined;
    const pass = !rejected && summary.jobs.every((j) =>
      j.status === "committed"
    ) &&
      summary.memories === 2 && summary.pairs.length === 1 &&
      seen.has("review") && summary.pairs[0].state === "linked" &&
      !!direct && direct.hits.length === 1 &&
      direct.hits[0].content.includes("ZX91") &&
      !saw(direct.hits) && pair(graph.hits) && saw(graph.hits) &&
      pair(reverse.hits) &&
      reverse.hits[1].content.includes("ZX91") &&
      (!driver ||
        answers?.direct_abstains && answers.graph_correct &&
          (checks?.decoy === "none" || checks?.review === "reject") &&
          checks.correction);
    console.log(
      JSON.stringify({
        intake,
        mode: driver ? "offline" : "scripted",
        ...summary,
        stages: [...seen],
        extracts,
        rejected,
        calls,
        direct: direct &&
          { ms: direct.ms, hits: direct.hits.length, month: saw(direct.hits) },
        graph: {
          ms: graph.ms,
          hits: graph.hits.length,
          month: saw(graph.hits),
          linked: pair(graph.hits),
        },
        reverse: {
          ms: reverse.ms,
          hits: reverse.hits.length,
          linked: pair(reverse.hits),
        },
        privacy_checks: 8,
        answers,
        controls: checks,
        pass: !!pass,
      }),
    );
    if (!pass) Deno.exitCode = 1;
  } finally {
    await gateway?.stop();
    await server.shutdown();
    db.close();
  }
}
try {
  await pilot();
} finally {
  await Deno.remove(root, { recursive: true });
}
