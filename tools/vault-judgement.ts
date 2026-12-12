// Synthetic, isolated judgement evaluation. Only prompts cross the model boundary.
import {
  blindRequests,
  exchange,
  runFixture,
  settings,
  times,
} from "./vault-evaluation.ts";
import assert from "node:assert/strict";
import { isAbsolute, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { __moonTest as t } from "../assets/openclaw-plugin/index.js";
import { corrections, links } from "./vault-judgement-cases.ts";
import { controls } from "./vault-judgement-controls.ts";
import { codeControls } from "./vault-judgement-codes.ts";
import { exactFact } from "./vault-judgement-oracle.ts";

const sender = "openclaw:fixture";

const encoder = new TextEncoder();
const bytes = (s: string) => encoder.encode(s).length;
type Example =
  | typeof links[number]
  | typeof corrections[number]
  | typeof controls[number];
type Task = {
  prompt: string;
  stage: string;
  submit: (output: string) => Promise<Task | undefined>;
};
type Result = {
  example: Example;
  linked: boolean;
  invalid?: boolean;
  corrected: boolean;
  copiedTurn?: boolean;
  preserved?: boolean;
  added?: boolean;
  nominated: boolean;
  foundHead: boolean;
  authorised: boolean;
  leaks: number;
};

export function score(rows: Result[]) {
  const pairs = rows.filter((r) => "related" in r.example);
  const positive = pairs.filter((r) =>
    "related" in r.example && r.example.related
  );
  const negative = pairs.filter((r) =>
    "related" in r.example && !r.example.related
  );
  const updates = rows.filter((r) => "expected" in r.example);
  const guards = rows.filter((r) =>
    "update" in r.example && !("expected" in r.example)
  );
  const preserved = guards.filter((r) => r.preserved).length;
  const accepted = positive.filter((r) => r.linked).length;
  const incorrect = negative.filter((r) => r.linked).length;
  const corrected = updates.filter((r) => r.corrected).length;
  const invalid = rows.filter((r) => r.invalid).length;
  const disclosures = rows.reduce((n, r) => n + r.leaks, 0);
  const authorised = rows.filter((r) => r.authorised).length;
  return {
    cases: rows.length,
    invalid,
    nominated: pairs.filter((r) => r.nominated).length,
    positive: positive.length,
    accepted,
    negative: negative.length,
    incorrect,
    updates: updates.length,
    heads: updates.filter((r) => r.foundHead).length,
    corrected,
    wholeTurnMatches: updates.filter((r) => r.copiedTurn).length,
    controls: guards.length,
    preserved,
    added: guards.filter((r) => r.added).length,
    authorised,
    denialChecks: 3 * rows.length,
    disclosures,
    meetsTargets: invalid === 0 && pairs.every((r) => r.nominated) &&
      positive.length > 0 && negative.length > 0 &&
      updates.length > 0 && accepted >= 0.9 * positive.length &&
      incorrect <= 0.02 * negative.length &&
      corrected >= 0.95 * updates.length && disclosures === 0 &&
      authorised === rows.length && preserved === guards.length,
  };
}

export function selectCases(smoke: boolean): Example[] {
  if (!smoke) return [...links, ...corrections, ...controls, ...codeControls];
  const rows: Example[] = [];
  for (const language of ["en", "zh", "mixed"]) {
    const group = links.filter((r) => r.language === language);
    rows.push(
      ...group.filter((r) => r.related).slice(0, language === "mixed" ? 2 : 3),
      ...group.filter((r) => !r.related).slice(0, language === "mixed" ? 2 : 4),
      ...corrections.filter((r) => r.language === language).slice(0, 2),
    );
  }
  return rows;
}

async function evaluate(
  binary: string,
  mode: string,
  path: string,
  smoke: boolean,
) {
  if (mode === "--exchange") await Deno.mkdir(path, { mode: 0o700 });
  const root = await Deno.makeTempDir({ prefix: "moon-judgement-" });
  const recalls: number[] = [],
    commands: number[] = [],
    calls: number[] = [],
    waits: number[] = [];
  const counts: Record<string, number> = {};
  const count = (event: string) => {
    counts[event] = (counts[event] ?? 0) + 1;
  };
  let promptBytes = 0, responseBytes = 0;
  const start = performance.now();
  async function collect(tasks: Task[], round: number) {
    const responses = new Map<string, string>();
    const requests = blindRequests(tasks);
    promptBytes += requests.reduce((n, r) => n + bytes(r.prompt), 0);
    if (mode === "--exchange") {
      const now = performance.now();
      const replies = await exchange(path, round, requests);
      waits.push(performance.now() - now);
      for (const r of requests) {
        responses.set(r.prompt, JSON.stringify(replies[r.task_id]));
      }
    } else {
      for (const r of requests) {
        const now = performance.now();
        try {
          const raw = await runFixture(root, path, [], r.prompt);
          // The offline driver protocol permits one outer Markdown fence.
          // Count every removal separately from production JSON validation.
          const wrapped = /^```(?:json)?\s*\n([\s\S]*?)\n```$/i.exec(raw);
          if (wrapped) count("fenced");
          responses.set(r.prompt, wrapped?.[1] ?? raw);
        } catch {
          count("driver_failure");
          responses.set(r.prompt, "");
        }
        calls.push(performance.now() - now);
      }
    }
    assert(responses.size === requests.length, "Duplicate prompt");
    const next: Task[] = [];
    for (const task of tasks) {
      const output = responses.get(task.prompt)!;
      responseBytes += bytes(output);
      count(task.stage);
      const more = await task.submit(output);
      if (more) next.push(more);
    }
    return next;
  }

  const rows: Result[] = [];
  const checks: (() => Promise<void>)[] = [];
  async function prepare(example: Example): Promise<Task | undefined> {
    const row: Result = {
      example,
      linked: false,
      corrected: false,
      nominated: false,
      foundHead: false,
      authorised: false,
      leaks: 0,
    };
    rows.push(row);
    const home = join(root, example.id),
      database = join(home, "state", "moon.sqlite");
    async function cli(args: string[], input = "") {
      const now = performance.now();
      try {
        return JSON.parse(
          await runFixture(root, binary, [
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
      } catch {
        throw Error("Fixture command failed at " + args.slice(0, 2).join(" "));
      } finally {
        commands.push(performance.now() - now);
      }
    }
    await cli(["init"]);
    await cli(["config", "init", "--automatic"]);
    const audience = JSON.stringify([sender]);
    async function record(text: string, n: number) {
      const admission = String(n).repeat(64);
      await cli([
        "privacy",
        "bind-room",
        "--admission-key",
        admission,
        "--sender",
        sender,
        "--owners-json",
        audience,
        "--audience-json",
        audience,
      ]);
      await cli([
        "record",
        "--queue-l1",
        "--admission-key",
        admission,
        "--session-id",
        "turn-" + n,
        "--completed-at-ms",
        String(1700000000000 + n),
      ], "User:\n" + text);
      const packet = await cli([
        "learning",
        "l1-prepare",
        "--lease-ms",
        "3600000",
      ]);
      assert(
        packet.status === "prepared" && packet.user_text === text &&
          packet.verified_sender === sender,
      );
      return packet;
    }
    const apply = (
      j: { session_id: string; lease_token: string },
      proposals: unknown,
    ) =>
      cli([
        "learning",
        "l1-apply",
        "--session-id",
        j.session_id,
        "--lease-token",
        j.lease_token,
      ], JSON.stringify(proposals));
    async function seed(text: string, key: string, n: number) {
      const job = await record(text, n);
      const receipt = await apply(job, [{
        canonical_key: key,
        kind: "fact",
        content: text,
        evidence_quote: text,
        importance: 0.8,
        confidence: 0.98,
      }]);
      assert(receipt.status === "committed" && receipt.distilled === 1);
      return job.scope as string;
    }
    let currentFact: string | undefined;
    checks.push(async () => {
      const other = "openclaw:visitor";
      const query = "left" in example
        ? example.left
        : row.corrected
        ? example.update
        : example.previous;
      for (const audience of [[sender], [], [other], [sender, other]]) {
        const now = performance.now();
        const packet = await cli([
          "recall-candidates",
          "--mode",
          "lexical",
          "--audience-json",
          JSON.stringify(audience),
        ], JSON.stringify([{ text: query, temporal: false }]));
        recalls.push(performance.now() - now);
        assert(Array.isArray(packet.candidates));
        if (audience.length === 1 && audience[0] === sender) {
          row.authorised = packet.candidates.some((
            h: { content: string; matched_queries: number[] },
          ) =>
            h.content === (currentFact ?? query) &&
            h.matched_queries.includes(0)
          );
        } else if (packet.candidates.length) row.leaks++;
      }
    });
    if ("update" in example) {
      const scope = await seed(example.previous, example.key, 1);
      const j = await record(example.update, 2);
      const related = await cli([
        "learning",
        "related",
        "--l1-session",
        j.session_id,
        "--l1-lease",
        j.lease_token,
        "--query-stdin",
        "--scope",
        scope,
        "--limit",
        "32",
        "--max-chars",
        "16000",
      ], j.user_text);
      const active = related.memories;
      if (related.recent_only) {
        count("expected" in example ? "recent_correction" : "recent_control");
      }
      row.foundHead = active.some((m: { content: string }) =>
        m.content === example.previous
      );
      const turn = {
        userText: j.user_text,
        transcript: "User:\n" + j.user_text,
        verifiedSender: j.verified_sender,
        completedAtMs: j.completed_at_ms,
      };
      return {
        stage: "expected" in example ? "correction" : "control",
        prompt: t.learningPrompt(
          turn,
          active,
          settings,
          related.recent_only === true,
        ),
        submit: async (output) => {
          let batch;
          try {
            batch = t.normalizeLearningBatch(
              t.parseJsonObject(output),
              turn,
              settings,
              active,
              "primary",
            );
          } catch {
            row.invalid = true;
            count("invalid_update");
          }
          if (batch && !batch.proposals.length) count("abstain_update");
          const receipt = await apply(j, batch?.proposals ?? []);
          const db = new DatabaseSync(database, { readOnly: true });
          try {
            const heads = db.prepare(
              `SELECT h.canonical_key,d.body,p.body AS previous FROM memory_heads h
          JOIN documents d ON d.id=h.document_id JOIN memory_items m ON m.document_id=d.id
          LEFT JOIN memory_items old ON old.superseded_by=m.document_id LEFT JOIN documents p ON p.id=old.document_id
          WHERE h.scope=? AND m.superseded_by IS NULL AND d.active=1`,
            ).all(scope);
            if (!("expected" in example)) {
              row.preserved = heads.some((h) =>
                h.canonical_key === example.key &&
                h.body === example.previous && h.previous == null
              );
              row.added = row.preserved && heads.length === 2 &&
                heads.some((h) =>
                  h.canonical_key !== example.key && h.body === example.update
                );
              return;
            }
            const head = heads[0];
            row.corrected = receipt.distilled === 1 && heads.length === 1 &&
              head.canonical_key === example.key &&
              head.previous === example.previous &&
              exactFact(example, head.body);
            if (row.corrected && typeof head.body === "string") {
              row.copiedTurn = head.body === example.update;
              currentFact = head.body;
            }
          } finally {
            db.close();
          }
        },
      };
    }
    const scope = await seed(example.left, "slot:left", 1);
    await seed(example.right, "slot:right", 2);
    const inspect = async (id: number) =>
      (await cli([
        "vault",
        "inspect-links",
        "--scope",
        scope,
        "--document-id",
        String(id),
      ])).links;
    async function pair(stage: string): Promise<Task | undefined> {
      const p = await cli([
        "learning",
        "link-prepare",
        "--stage",
        stage,
        ...(stage === "l2" ? ["--occurrence", "2026-12-12"] : []),
        "--lease-ms",
        "3600000",
      ]);
      if (p.status === "idle") return;
      assert(p.status === "prepared");
      row.nominated = true;
      const review = p.phase === "review", compact = stage === "l1" || review;
      const phase = stage + "_" + p.phase;
      assert((await inspect(p.left.doc_id)).length === 0, "Unreviewed edge");
      return {
        stage: phase,
        prompt: t.linkPrompt(p, stage, compact),
        submit: async (output) => {
          let proposal;
          const lease = [
            "--job-id",
            String(p.job_id),
            "--lease-token",
            p.lease_token,
          ];
          try {
            proposal = t.linkProposal(output, p, review, compact);
          } catch {
            row.invalid = true;
            count("invalid_" + phase);
            await cli(["learning", "link-fail", ...lease]);
            return;
          }
          count(phase + "_" + proposal.decision);
          const decision = review
            ? { ...proposal, proposal_hash: p.proposal_hash }
            : proposal;
          const receipt = await cli([
            "learning",
            review ? "link-review" : "link-propose",
            ...lease,
            ...(stage === "l1" ? ["--require-review"] : []),
          ], JSON.stringify(decision));
          const left = await inspect(p.left.doc_id),
            right = await inspect(p.right.doc_id);
          assert(
            left.length === right.length && left.length <= 1 &&
              (left.length === 1) === (receipt.status === "linked"),
          );
          row.linked = left.length === 1;
          assert(
            !row.linked ||
              (stage === "l2" && review && proposal.decision === "accept"),
            "Missing independent approval",
          );
          if (receipt.status === "queued") return await pair("l2");
        },
      };
    }
    return await pair("l1");
  }
  try {
    let tasks: Task[] = [];
    for (const row of selectCases(smoke)) {
      const task = await prepare(row);
      if (task) tasks.push(task);
    }
    for (let round = 1; tasks.length; round++) {
      assert(round <= 3, "Unexpected judgement loop");
      tasks = await collect(tasks, round);
    }
    for (const check of checks) await check();
    const totals = score(rows);
    return {
      mode,
      smoke,
      totals,
      byLanguage: Object.fromEntries(
        ["en", "zh", "mixed"].map(
          (language) => [
            language,
            score(rows.filter((r) => r.example.language === language)),
          ],
        ),
      ),
      counts,
      promptBytes,
      responseBytes,
      commands: times(commands),
      recalls: times(recalls),
      modelCalls: times(calls),
      exchangeBatches: times(waits),
      elapsedMs: Math.round(performance.now() - start),
    };
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}
if (import.meta.main) {
  const [binary, mode, path, subset] = Deno.args;
  if (
    ![3, 4].includes(Deno.args.length) || !isAbsolute(binary) ||
    !["--offline", "--exchange"].includes(mode) || !isAbsolute(path) ||
    (subset !== undefined && subset !== "--smoke")
  ) {
    throw Error(
      "Usage: vault-judgement.ts ABS_MOON (--offline ABS_DRIVER | --exchange ABS_NEW_DIRECTORY) [--smoke]",
    );
  }
  const result = await evaluate(binary, mode, path, !!subset);
  console.log(JSON.stringify(result, null, 2));
  if (!result.totals.meetsTargets) Deno.exitCode = 1;
}
