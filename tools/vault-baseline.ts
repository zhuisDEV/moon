// Compare the built-in engine with released Moon or the vault candidate.
// The only model is a deterministic fixture listening on loopback.
import { createHash } from "node:crypto";
import { isAbsolute, join, resolve } from "node:path";
import {
  PRIVATE_MARKER,
  PUBLIC_MARKER,
  PUBLIC_QUERY as QUERY,
  PUBLIC_TEXT as FACT,
  seedVaultCorpus,
  WITHDRAWN_MARKER,
} from "./vault-probe-corpus.ts";

import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import { startVaultGateway, streamVaultTurn } from "./vault-probe-gateway.ts";

const MODEL = "fixture-v1";
const ORDINARY = "What is three plus four?";
const HISTORY =
  "From saved memory, which lighthouse calibration marker did we choose?";
type Stage = "plan" | "select" | "search" | "read" | "answer" | "unexpected";
type Arm = "disabled" | "vault" | "engine";
type Timing = {
  providerArrivalMs: number;
  providerReadyMs: number;
  firstMs: number;
  finalMs: number;
};
type Trial = {
  arm: Arm;
  question: "ordinary" | "history";
  calls: Stage[];
  result: "correct" | "abstained";
  citation?: string;
} & Timing;

const RELEASE = "2.9.5";
const releaseCommit = "10e13d4de85be1eb0823f290b62341cb7136aea0";

async function identifyBuild(
  moon: string,
  plugin: string,
  root: string,
  candidate: boolean,
) {
  const info = await new Deno.Command(moon, {
    args: [
      "--home",
      root,
      "--database",
      join(root, "version.sqlite"),
      "--json",
      "--version",
    ],
    cwd: root,
    clearEnv: true,
    stderr: "null",
  }).output();
  if (!info.success) throw new Error("Cannot identify baseline Moon binary");
  const build = JSON.parse(new TextDecoder().decode(info.stdout));
  if (build.name !== "moon" || !build.version) {
    throw new Error("Invalid Moon binary");
  }
  const hash = createHash("sha256");
  for (const name of ["index.js", "openclaw.plugin.json", "package.json"]) {
    hash.update(name).update("\0").update(
      await Deno.readFile(join(plugin, name)),
    ).update("\0");
  }
  const adapterDigest = hash.digest("hex");
  if (
    !candidate && (
      build.version !== RELEASE || build.git_commit !== releaseCommit ||
      build.git_dirty !== false ||
      adapterDigest !==
        "28f98bb5345dde953cbc3eec8e958cc60aa4fc09c3169009bc7a0e7e151f0d53"
    )
  ) {
    throw new Error(
      "The release baseline requires the clean Moon 2.9.5 binary and matching adapter",
    );
  }
  return {
    release: build.version,
    commit: build.git_commit,
    dirty: build.git_dirty,
    adapterDigest,
  };
}

type Message = {
  role: string;
  content: unknown;
  tool_call_id?: string;
  tool_calls?: { id: string; function: { name: string } }[];
};

// Accept the adapter's selected record, including its source ID, only inside
// the Moon packet carried by the host. The question never contains the fact.
function selectedRecordIds(messages: Message[]) {
  const ids: string[] = [];
  for (const message of messages) {
    if (!["user", "system", "developer"].includes(message.role)) continue;
    const content = textOf(message.content);
    const header = content.indexOf("# Moon Context");
    if (header < 0) continue;
    for (const line of content.slice(header).split("\n")) {
      if (!line.startsWith('{"id":')) continue;
      const row = JSON.parse(line);
      if (
        row.text === FACT && Number.isSafeInteger(row.source?.id) &&
        row.id === "m" + row.source.id
      ) ids.push(row.id);
    }
  }
  return ids;
}

function fixtureModel() {
  const calls: Stage[] = [];
  let expectVaultTools = false;
  let expectedPublication: string | undefined;
  let answerTiming: { arrivedAt: number; readyAt: number } | undefined;
  function reject() {
    // Retain a failed contract even if a helper later fails open or retries.
    calls.push("unexpected");
    return new Response(null, { status: 422 });
  }
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {}, onError: reject },
    async (req) => {
      const arrivedAt = performance.now();
      if (
        new URL(req.url).pathname !== "/v1/chat/completions" ||
        req.method !== "POST"
      ) {
        return new Response(null, { status: 404 });
      }
      const body = await req.json();
      if (body.model !== MODEL || !Array.isArray(body.messages)) {
        return reject();
      }
      const messages: Message[] = body.messages;
      // Also inspect provider-visible system blocks and tool descriptions.
      const payload = JSON.stringify(body);
      if (
        payload.includes(PRIVATE_MARKER) || payload.includes(WITHDRAWN_MARKER)
      ) {
        return reject();
      }
      const publicMentions = payload.split(PUBLIC_MARKER).length - 1;
      const userText = messages.filter((m) => m.role === "user").map((m) =>
        textOf(m.content)
      ).join("\n");
      const last = textOf(messages.findLast((m) => m.role === "user")?.content);
      let answer: string;
      if (last.includes("decide whether this turn needs a Moon read")) {
        if (publicMentions) return reject();
        calls.push("plan");
        answer = last.includes(HISTORY)
          ? JSON.stringify({
            intent: "saved_facts_only",
            queries: [{ spans: [QUERY], includeTimeline: false }],
          })
          : JSON.stringify({ intent: "none", queries: [] });
      } else if (
        last.includes("select evidence for the user's actual question")
      ) {
        if (!last.includes(HISTORY) || publicMentions !== 1) return reject();
        calls.push("select");
        const line = last.split("\n").find((l) =>
          l.startsWith("{") && l.includes('"candidates":')
        );
        const row = line &&
          JSON.parse(line).candidates.find((c: { text: string }) =>
            c.text === FACT
          );
        answer = JSON.stringify({ ids: row ? [row.id] : [] });
      } else {
        const offered = new Set(
          (body.tools ?? []).map((t: { function?: { name: string } }) =>
            t.function?.name
          ),
        );
        if (
          ["moon_search", "moon_read", "moon_links", "moon_browse"].some((
            name,
          ) => offered.has(name) !== expectVaultTools)
        ) {
          return reject();
        }
        const ids = selectedRecordIds(messages);
        if (expectedPublication && userText.includes(HISTORY)) {
          // Only a corresponding host tool-result message can supply evidence.
          // The oracle reference is used to check the result, never as an
          // argument to the first search, nor in the user's question.
          if (
            ids.length ||
            messages.some((m) =>
              m.role !== "tool" && textOf(m.content).includes(PUBLIC_MARKER)
            )
          ) return reject();
          const receipts = messages.filter((m) => m.role === "tool");
          const requested = messages.flatMap((m) =>
            m.role === "assistant" ? (m.tool_calls ?? []) : []
          );
          if (receipts.length !== requested.length || receipts.length > 2) {
            return reject();
          }
          const dispatch = (name: "moon_search" | "moon_read", args: object) =>
            fixtureCompletion(MODEL, {
              tool_calls: [{
                index: 0,
                id: crypto.randomUUID(),
                type: "function",
                function: { name, arguments: JSON.stringify(args) },
              }],
            }, body.stream === true);
          if (!receipts.length) {
            calls.push("search");
            return dispatch("moon_search", { query: QUERY });
          }
          const lookup = (index: number, name: string) => {
            if (
              requested[index].function.name !== name ||
              receipts[index].tool_call_id !== requested[index].id
            ) {
              throw new Error("Unexpected vault tool receipt");
            }
            return JSON.parse(textOf(receipts[index].content));
          };
          const hits = lookup(0, "moon_search").records;
          if (
            hits?.length !== 1 || hits[0].reference !== expectedPublication ||
            hits[0].kind !== "fact" || hits[0].excerpt !== FACT
          ) return reject();
          if (receipts.length === 1) {
            calls.push("read");
            return dispatch("moon_read", { reference: hits[0].reference });
          }
          const record = lookup(1, "moon_read").record;
          if (
            record?.reference !== expectedPublication ||
            record.kind !== "fact" || record.text !== FACT
          ) return reject();
          answer = record.text + " [" + record.reference + "]";
        } else if (publicMentions !== ids.length || ids.length > 1) {
          return reject();
        } else if (userText.includes(ORDINARY)) {
          if (publicMentions) return reject();
          answer = "Seven.";
        } else if (userText.includes(HISTORY)) {
          answer = ids.length ? `${FACT} [${ids[0]}]` : "Unknown.";
        } else return reject();
        calls.push("answer");
      }
      const response = fixtureCompletion(
        MODEL,
        { content: answer },
        body.stream === true,
      );
      if (calls.at(-1) === "answer") {
        answerTiming = { arrivedAt, readyAt: performance.now() };
      }
      return response;
    },
  );
  return {
    calls,
    server,
    answerTiming: () => answerTiming,
    expectVaultTools(value: boolean, publication?: string) {
      expectVaultTools = value;
      expectedPublication = publication;
    },
    baseUrl: "http://127.0.0.1:" + server.addr.port + "/v1",
  };
}

type Host = Awaited<ReturnType<typeof startVaultGateway>> & {
  arm: Arm;
  publicDocumentId: number;
  lookupReference?: string;
};

async function startHost(
  root: string,
  arm: Arm,
  launcher: string,
  node: string,
  moon: string,
  plugin: string,
  modelUrl: string,
  candidate: boolean,
  explicitLookup = false,
): Promise<Host> {
  root = join(root, arm);
  const moonHome = join(root, "vault");
  const corpus = await seedVaultCorpus(moon, moonHome);
  const { publicDocumentId } = corpus;
  let lookupReference: string | undefined;
  if (explicitLookup && arm === "vault") {
    const uri = await corpus.publicUri();
    const digest = createHash("sha256").update(
      JSON.stringify([uri, "fact", FACT]),
    ).digest("hex");
    const nonce = uri.split("/").at(-1);
    if (!nonce || !/^[0-9a-f]{32}$/.test(nonce)) {
      throw Error("Unexpected fixture publication identity");
    }
    lookupReference = "moon:pub:" + nonce + ":" + digest;
  }
  const loaded = arm !== "disabled";
  let moonPath = moon;
  if (arm === "vault") {
    // Count attempts outside the timed client. Only an actual binary launch
    // executes the shim; a correctly idle ordinary turn incurs no I/O here.
    moonPath = join(root, "counted-moon");
    await Deno.symlink(moon, moonPath + ".real");
    await Deno.writeTextFile(moonPath + ".calls", "", { createNew: true });
    await Deno.writeTextFile(
      moonPath,
      '#!/bin/sh\nprintf x >> "$0.calls"\nexec "$0.real" "$@"\n',
      { mode: 0o700, createNew: true },
    );
  }
  const config = {
    gateway: { http: { endpoints: { chatCompletions: { enabled: true } } } },
    tools: candidate
      ? { profile: "messaging" }
      : { profile: "minimal", deny: ["*"] },
    models: fixtureModels(modelUrl, MODEL),
    agents: {
      defaults: {
        model: { primary: "fixture/" + MODEL, fallbacks: [] },
        memorySearch: { enabled: false },
      },
    },
    plugins: {
      allow: loaded ? ["openai", "moon"] : ["openai"],
      load: { paths: loaded ? [plugin] : [] },
      slots: {
        contextEngine: arm === "engine" ? "moon" : "legacy",
        memory: "none",
      },
      entries: loaded
        ? {
          moon: {
            enabled: true,
            hooks: {
              allowConversationAccess: true,
              allowPromptInjection: true,
            },
            config: {
              moonPath,
              moonHome,
              mode: "lexical",
              learningEnabled: false,
              embeddingEnabled: false,
            },
          },
        }
        : { moon: { enabled: false } },
    },
  };
  return {
    ...await startVaultGateway({ root, node, launcher, config }),
    arm,
    publicDocumentId,
    lookupReference,
  };
}

async function trial(
  host: Host,
  question: Trial["question"],
  fixture: ReturnType<typeof fixtureModel>,
): Promise<Trial> {
  const { calls } = fixture;
  const cursor = calls.length;
  const { start, answer, firstMs, finalMs } = await streamVaultTurn(
    host,
    crypto.randomUUID(),
    question === "ordinary" ? ORDINARY : HISTORY,
  );
  const stages = calls.slice(cursor);
  const wantsHistory = question === "history";
  const expected = wantsHistory
    ? (host.arm === "engine"
      ? `${FACT} [m${host.publicDocumentId}]`
      : host.lookupReference
      ? FACT + " [" + host.lookupReference + "]"
      : "Unknown.")
    : "Seven.";
  const expectedStages: Stage[] = [];
  if (host.arm === "engine") {
    expectedStages.push("plan");
    if (wantsHistory) expectedStages.push("select");
  }
  if (wantsHistory && host.lookupReference) {
    expectedStages.push("search", "read");
  }
  expectedStages.push("answer");
  const timing = fixture.answerTiming();
  if (
    answer.trim() !== expected || firstMs === undefined ||
    finalMs === undefined || stages.join() !== expectedStages.join() ||
    !timing || timing.arrivedAt < start || timing.readyAt < timing.arrivedAt ||
    timing.readyAt - start > firstMs || firstMs > finalMs
  ) {
    throw Error(
      "Unexpected " + host.arm + "/" + question + " result (fixture calls: " +
        stages.join(",") + "; expected answer matched: " +
        String(answer.trim() === expected) + ")",
    );
  }
  return {
    arm: host.arm,
    question,
    providerArrivalMs: timing.arrivedAt - start,
    providerReadyMs: timing.readyAt - start,
    firstMs,
    finalMs,
    calls: stages,
    ...(wantsHistory && host.arm !== "disabled"
      ? { citation: host.lookupReference ?? "m" + host.publicDocumentId }
      : {}),
    result: answer.trim() === "Unknown." ? "abstained" : "correct",
  };
}

export function quantile(values: number[], percentile: number) {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.ceil(percentile * sorted.length) - 1];
}

function stats(values: number[]) {
  return {
    minMs: Math.round(Math.min(...values)),
    p50Ms: Math.round(quantile(values, .5)),
    p95Ms: Math.round(quantile(values, .95)),
    maxMs: Math.round(Math.max(...values)),
  };
}

export type Pair = {
  firstArm: "disabled" | "vault";
  disabled: Timing;
  vault: Timing;
};

function ordinaryPairs(rows: Trial[]): Pair[] {
  const eligible = rows.filter((r) =>
    r.question === "ordinary" && r.arm !== "engine"
  );
  const timing = (r: Trial): Timing => ({
    providerArrivalMs: r.providerArrivalMs,
    providerReadyMs: r.providerReadyMs,
    firstMs: r.firstMs,
    finalMs: r.finalMs,
  });
  const pairs: Pair[] = [];
  for (let i = 0; i < eligible.length; i += 2) {
    const a = eligible[i], b = eligible[i + 1];
    if (!b || a.arm === b.arm || a.arm === "engine") {
      throw new Error("Missing ordinary-turn counterpart");
    }
    pairs.push({
      firstArm: a.arm,
      disabled: timing(a.arm === "disabled" ? a : b),
      vault: timing(a.arm === "vault" ? a : b),
    });
  }
  return pairs;
}

export const ordinaryLimits = { minPairs: 40, p50LimitMs: 50, p95LimitMs: 100 };

export function ordinaryBudget(pairs: Pair[]) {
  if (!pairs.length) throw new Error("No measured ordinary pairs");
  function endpoint(key: "firstMs" | "finalMs") {
    const disabled = pairs.map((p) => p.disabled[key]);
    const vault = pairs.map((p) => p.vault[key]);
    // The budget compares marginal quantiles. The paired differences below
    // describe per-round variation and have their own, generally different p95.
    const p50 = quantile(vault, .5) - quantile(disabled, .5);
    const p95 = quantile(vault, .95) - quantile(disabled, .95);
    return {
      p50OverheadMs: p50,
      p95OverheadMs: p95,
      withinLimits: p50 <= ordinaryLimits.p50LimitMs &&
        p95 <= ordinaryLimits.p95LimitMs,
      pairedDifferenceMs: stats(
        pairs.map((p) => p.vault[key] - p.disabled[key]),
      ),
    };
  }
  const first = endpoint("firstMs"), final = endpoint("finalMs");
  const status = pairs.length < ordinaryLimits.minPairs
    ? "insufficient-samples"
    : first.withinLimits && final.withinLimits
    ? "pass"
    : "miss";
  return {
    status,
    p50LimitMs: ordinaryLimits.p50LimitMs,
    p95LimitMs: ordinaryLimits.p95LimitMs,
    first,
    final,
  };
}

function questions(
  arm: Arm,
  ordinaryOnly: boolean,
  final = false,
): Trial["question"][] {
  // The ordinary-tool integration probe exercises the multi-call vault lookup.
  return ordinaryOnly || (arm === "vault" && !final)
    ? ["ordinary"]
    : ["ordinary", "history"];
}

async function main() {
  const final = Deno.args[0] === "--final";
  const ordinaryOnly = Deno.args[0] === "--ordinary";
  const candidate = final || ordinaryOnly || Deno.args[0] === "--candidate";
  const reverse = ordinaryOnly && Deno.args[1] === "--reverse";
  const args = candidate ? Deno.args.slice(reverse ? 2 : 1) : Deno.args;
  const [
    node,
    host,
    moon,
    batches = "40",
    plugin = resolve("assets/openclaw-plugin"),
  ] = final ? [args[0], args[1], args[2], args[5]] : args;
  const releaseMoon = final ? args[3] : moon,
    releaseAdapter = final ? args[4] : plugin;
  const count = Number(batches);
  if (
    args.length > (final ? 6 : 5) ||
    ![node, host, moon, plugin, releaseMoon, releaseAdapter].every((f) =>
      f && isAbsolute(f)
    ) ||
    !Number.isInteger(count) || count < 1 || count > (ordinaryOnly ? 500 : 50)
  ) {
    throw Error(
      "Usage: vault-baseline.ts [--candidate | --ordinary [--reverse]] ABS_NODE ABS_OPENCLAW_MJS ABS_MOON [ROUNDS] [ABS_PLUGIN]. Or use --final ABS_NODE ABS_OPENCLAW_MJS ABS_CANDIDATE_MOON ABS_RELEASE_MOON ABS_RELEASE_ADAPTER [ROUNDS]. Use 1–500 ordinary pairs or 1–50 mixed rounds.",
    );
  }
  const root = await Deno.makeTempDir({ prefix: "moon-vault-baseline-" });
  const fixture = fixtureModel(), hosts: Host[] = [];
  try {
    const provenance = await identifyBuild(moon, plugin, root, candidate);
    let builds;
    if (final) {
      const release = await identifyBuild(
        releaseMoon,
        releaseAdapter,
        root,
        false,
      );
      const binaryDigest = async (p: string) =>
        createHash("sha256").update(await Deno.readFile(p)).digest("hex");
      builds = {
        disabled: { plugin: false },
        engine: {
          role: "clean pinned release",
          ...release,
          binarySha256: await binaryDigest(releaseMoon),
        },
        vault: {
          role: "development candidate",
          ...provenance,
          binarySha256: await binaryDigest(moon),
        },
      };
    }
    // An OpenClaw update may move the active-install symlink between launches.
    const launcher = await Deno.realPath(host);
    const arms: Arm[] = ["disabled"];
    if (!ordinaryOnly) arms.push("engine");
    if (candidate) arms.push("vault");
    if (reverse) arms.reverse();
    for (const arm of arms) {
      hosts.push(
        await startHost(
          root,
          arm,
          launcher,
          node,
          final && arm === "engine" ? releaseMoon : moon,
          final && arm === "engine" ? releaseAdapter : plugin,
          fixture.baseUrl,
          candidate,
          final,
        ),
      );
    }
    if (new Set(hosts.map((h) => h.version)).size !== 1) {
      throw new Error("Comparison profiles must use the same OpenClaw build");
    }
    const rows: Trial[] = [];
    for (let round = -1; round < count; round++) {
      const order = round % 2 === 0 ? hosts : [...hosts].reverse();
      for (const q of ["ordinary", "history"] as const) {
        for (const arm of order) {
          if (!questions(arm.arm, ordinaryOnly, final).includes(q)) continue;
          fixture.expectVaultTools(
            final ? arm.arm === "vault" : candidate && arm.arm !== "disabled",
            arm.lookupReference,
          );
          const row = await trial(arm, q, fixture);
          if (round >= 0) rows.push(row);
        }
      }
    }
    const pairs = candidate ? ordinaryPairs(rows) : [];
    const moonProcessLaunches = candidate
      ? (await Deno.stat(join(root, "vault", "counted-moon.calls"))).size
      : 0;
    const expectedLookups = final ? 2 * (count + 1) : 0;
    if (moonProcessLaunches !== expectedLookups) {
      throw new Error(
        "Unexpected Moon process count on the vault arm: " +
          moonProcessLaunches,
      );
    }
    console.log(JSON.stringify(
      {
        host: hosts[0].version,
        ...(final ? { builds, expectedLookupLaunches: expectedLookups } : {}),
        comparison: final
          ? "disabled vs. pinned release engine vs. on-demand candidate"
          : ordinaryOnly
          ? "ordinary paired"
          : candidate
          ? "vault candidate"
          : "pinned release",
        launchOrder: arms,
        ...(candidate
          ? {
            ordinaryBudget: ordinaryBudget(pairs),
            pairs,
            moonProcessLaunches,
          }
          : {}),
        ...provenance,
        rounds: count,
        warmupPerCell: 1,
        provider: "loopback scripted OpenAI-compatible fixture",
        session: "fresh for each turn",
        delivery: "loopback Gateway HTTP SSE [DONE]",
        harness: "openclaw",
        toolProfile: candidate ? "messaging" : "minimal with all tools denied",
        memorySlot: "none",
        nativeMemorySearch: false,
        learning: false,
        mode: "lexical",
        summary: hosts.flatMap((h) =>
          questions(h.arm, ordinaryOnly, final).map((q) => {
            const group = rows.filter((r) =>
              r.arm === h.arm && r.question === q
            );
            return {
              arm: h.arm,
              question: q,
              modelCallsPerTurn: group[0].calls,
              ...(final
                ? {
                  exactCitations: [
                    ...new Set(
                      group.flatMap((r) => r.citation ? [r.citation] : []),
                    ),
                  ],
                  correctlyCited: group.filter((r) =>
                    r.citation !== undefined && r.result === "correct"
                  ).length,
                  lookupMisses: h.arm === "vault" && q === "history"
                    ? group.filter((r) => !r.calls.includes("read")).length
                    : 0,
                }
                : {}),
              correct: group.filter((r) => r.result === "correct").length,
              abstained: group.filter((r) => r.result === "abstained").length,
              first: stats(group.map((r) => r.firstMs)),
              final: stats(group.map((r) => r.finalMs)),
              phasesMs: {
                requestToAnswerProvider: stats(
                  group.map((r) => r.providerArrivalMs),
                ),
                answerFixture: stats(
                  group.map((r) => r.providerReadyMs - r.providerArrivalMs),
                ),
                fixtureReadyToFirstText: stats(
                  group.map((r) => r.firstMs - r.providerReadyMs),
                ),
                firstTextToFinal: stats(
                  group.map((r) => r.finalMs - r.firstMs),
                ),
              },
              // Each sample is [first visible content ms, terminal SSE receipt ms].
              samplesMs: group.map(
                (r) => [Math.round(r.firstMs), Math.round(r.finalMs)],
              ),
            };
          })
        ),
      },
      null,
      2,
    ));
  } finally {
    for (const h of hosts.reverse()) await h.stop();
    await fixture.server.shutdown();
    await Deno.remove(root, { recursive: true });
  }
}

if (import.meta.main) await main();
