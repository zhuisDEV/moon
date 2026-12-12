// A single, empty vault. No fixture ever supplies a correction ID, key or pair.
// Only the admission stream and the model's outputs reach the writer.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { isAbsolute } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { stories } from "./vault-history-cases.ts";
import { blindRequests, exchange, times } from "./vault-evaluation.ts";
import {
  guest,
  HistoryWorker,
  owner,
  type Turn,
  type Work,
} from "./vault-history-worker.ts";

const outsider = "openclaw:visitor";
const day = 86_400_000;
type Entry = Turn & {
  kind: "first" | "second" | "decoy" | "control" | "skip" | "update";
  story: number;
};
export function stream() {
  const waves: Entry[][] = [[], [], []];
  const add = (
    wave: number,
    story: number,
    kind: Entry["kind"],
    text: string,
    readers = [owner],
    sender = owner,
  ) => {
    waves[wave].push({
      text,
      kind,
      story,
      sender,
      readers,
      at: 1700000000000 + [0, 3, 17][wave] * day + waves[wave].length * 60000,
    });
  };
  for (const [i, s] of stories.entries()) {
    add(0, i, "first", s.first);
    // Separate conversations intentionally reuse identifiers. A private
    // reader cannot donate their facts to a later, larger audience.
    if (i % 2 === 0) {
      add(
        0,
        i,
        "control",
        "My private index " + s.query + " is filed under Cedar " + (i + 110) +
          ".",
        [guest],
        guest,
      );
    } else {
      add(
        0,
        i,
        "control",
        "共享索引 " + s.query + " 的存档位置是海棠架第 " + (i + 40) + " 层。",
        [owner, guest],
      );
    }
    const question = i % 2 === 0
      ? "Could you check whether " + s.query + " has any new notices?"
      : "能查一下 " + s.query + " 有没有新通知吗？";
    add(i % 4 < 2 ? 0 : 1, i, "skip", question);
    add(1, i, "decoy", s.decoy);
    const other = (i + 11) % stories.length;
    add(1, other, "second", stories[other].second);
    add(2, i, "update", s.update);
  }
  return waves;
}

type Claim = {
  id: number;
  key: string;
  body: string;
  scope: string;
  next: number | null;
  head: number;
  session: string;
};
function pairId(a: number, b: number) {
  return [a, b].sort((x, y) => x - y).join("/");
}
type Hit = Pick<
  Awaited<ReturnType<HistoryWorker["recall"]>>[number],
  "document_id" | "matched_queries" | "via"
>;

export function recallResult(hits: Hit[], anchor?: number, peer?: number) {
  const direct = hits.some((h) =>
    h.document_id === anchor && h.matched_queries.includes(0)
  );
  const linked = direct && hits.some((h) =>
    h.document_id === peer &&
    h.via?.anchor_id === anchor && h.matched_queries.length === 0
  );
  return { direct, linked };
}

export function canRead(readers: string[], audience: string[]) {
  return audience.length > 0 && audience.every((x) => readers.includes(x));
}

// Replay an actual blinded run. Never infer a response from the expected pair
// or from an approximate match. A new prompt requires a new judgement.
export function replayAnswers(
  rows: Map<string, unknown>,
  work: { prompt: string }[],
) {
  return new Map(work.map(({ prompt }) => {
    const digest = createHash("sha256").update(prompt).digest("hex");
    assert(rows.has(digest), "Unseen prompt in replay " + digest);
    const reply = rows.get(digest);
    rows.delete(digest);
    return [prompt, JSON.stringify(reply)];
  }));
}

export async function evaluateHistory(
  binary: string,
  path: string,
  bounded = false,
) {
  const replay = path === "--replay";
  const recorded = new Map<string, unknown>();
  if (replay) {
    const inputs = ["vault-history-replies.jsonl"];
    if (bounded) inputs.push("vault-history-bounded.jsonl");
    for (const file of inputs) {
      const data = await Deno.readTextFile(
        new URL("../tests/fixtures/" + file, import.meta.url),
      );
      for (const line of data.trim().split("\n")) {
        const [hash, response] = JSON.parse(line);
        // The capped run skipped specific negatives. Its delta must never
        // remove a learning response, a positive or a reviewer decision.
        if (response === null) {
          const old = recorded.get(hash) as { decision?: string } | undefined;
          assert.equal(old?.decision, "none");
          recorded.delete(hash);
        } else {
          assert(!recorded.has(hash), "Duplicate replay input");
          recorded.set(hash, response);
        }
      }
    }
  } else await Deno.mkdir(path, { mode: 0o700 });
  const home = await Deno.makeTempDir({ prefix: "moon-history-" });
  const worker = new HistoryWorker(binary, home, bounded);
  const start = performance.now(), waits: number[] = [], recalls: number[] = [];
  const encoder = new TextEncoder();
  let round = 0, promptBytes = 0, replyBytes = 0, dispatches = 0;
  let invalid = 0, skipsSaved = 0, targets = 0, wrongLinks = 0, otherPairs = 0;
  const batches: Record<string, unknown>[] = [];
  const entries: Entry[] = [];
  const byScope = new Map<string, string>();
  const matches = new Map<string, Claim>();
  function get(kind: string, i: number) {
    return matches.get(kind + "/" + i);
  }
  function reload() {
    const db = new DatabaseSync(worker.database, { readOnly: true });
    try {
      const facts = db.prepare(
        `SELECT d.id,m.canonical_key AS key,d.scope,d.body,m.superseded_by AS next,
                e.session_id AS session,h.document_id AS head
         FROM memory_items m JOIN documents d ON d.id=m.document_id
         LEFT JOIN memory_heads h ON h.scope=m.identity_scope AND h.canonical_key=m.canonical_key
         JOIN memory_citations c ON c.memory_document_id=d.id
         JOIN evidence_sessions e ON e.id=c.evidence_session_id`,
      ).all() as unknown as Claim[];
      assert.equal(
        new Set(facts.map((f) => f.id)).size,
        facts.length,
        "Different turns collapsed into one document",
      );
      matches.clear();
      for (const f of facts) {
        assert.equal(
          f.head,
          f.next ?? f.id,
          "Current head differs from the cited revision chain",
        );
        const item = entries[Number(f.session.slice(5)) - 1];
        assert(
          item &&
            byScope.get(f.scope) ===
              JSON.stringify([item.sender, ...item.readers]),
          "Wrong speaker or audience",
        );
        const label = item.kind + "/" + item.story;
        assert(
          !matches.has(label),
          "More than one claim for a single statement",
        );
        matches.set(label, f);
      }
      return new Map(facts.map((f) => [f.id, f]));
    } finally {
      db.close();
    }
  }
  async function submit(name: string, work: Work[]) {
    if (!work.length) return;
    let answers: Map<string, string>;
    if (replay) {
      answers = replayAnswers(recorded, work);
    } else {
      const request = blindRequests(work);
      const now = performance.now();
      const replies = await exchange(path, ++round, request);
      waits.push(performance.now() - now);
      answers = new Map(
        request.map((r) => [r.prompt, JSON.stringify(replies[r.task_id])]),
      );
    }
    assert(answers.size === work.length, "Duplicate worker prompt");
    const result: Record<string, number> = {};
    const statuses: string[] = [];
    for (const job of work) {
      dispatches++;
      const answer = answers.get(job.prompt)!;
      promptBytes += encoder.encode(job.prompt).length;
      replyBytes += encoder.encode(answer).length;
      const status = await job.apply(answer);
      statuses.push(status);
      if (status === "invalid") invalid++;
      result[status] = (result[status] ?? 0) + 1;
    }
    batches.push({ name, calls: work.length, result });
    return statuses;
  }
  async function intake(wave: Entry[], index: number) {
    const work: Work[] = [], active = reload();
    for (const item of wave) {
      const j = await worker.admit(item);
      const key = JSON.stringify([item.sender, ...item.readers]);
      assert(!byScope.has(j.scope) || byScope.get(j.scope) === key);
      byScope.set(j.scope, key);
      assert(
        j.ids.every((id) => active.get(id)?.scope === j.scope),
        "Incorrect speaker in learning prompt",
      );
      if (
        item.kind === "update" &&
        j.ids.includes(get("first", item.story)?.id ?? -1)
      ) targets++;
      work.push(j);
      entries.push(item);
    }
    const statuses = await submit("intake-" + index, work);
    skipsSaved +=
      wave.filter((item, i) =>
        item.kind === "skip" && statuses?.[i] === "saved"
      ).length;
    reload();
  }
  let night = 0;
  async function link(phase: "first" | "update", limit: number) {
    const claims = reload();
    const expected = new Set<string>();
    for (const i of stories.keys()) {
      const a = get(phase, i), b = get("second", i);
      if (a && b) expected.add(pairId(a.id, b.id));
    }
    const considered = new Set<string>(), accepted = new Set<string>();
    const inspect = (j: Work) => {
      assert(
        j.ids.every((id) =>
          claims.get(id)?.scope === j.scope && claims.get(id)?.next === null
        ),
      );
      const id = pairId(j.ids[0], j.ids[1]);
      considered.add(id);
      return id;
    };
    const pending: Work[] = [];
    for (let i = 0; i < limit; i++) {
      const j = await worker.pair();
      if (!j) break;
      inspect(j);
      pending.push(j);
    }
    await submit(phase + "-proposals", pending);
    // Use the default eight slots per occurrence. Never advance the machine
    // clock, rewrite the review queue or choose which candidates get a slot.
    for (let pass = 0; pass < 3; pass++) {
      const review: Work[] = [];
      for (let d = 0; d < 4; d++) {
        const date = new Date(Date.UTC(2026, 9, 1 + night++)).toISOString()
          .slice(0, 10);
        let taken = 0;
        for (; taken < 8; taken++) {
          const job = await worker.pair(date);
          if (!job) break;
          inspect(job);
          review.push(job);
        }
        if (taken < 8) break;
      }
      if (!review.length) break;
      const result = await submit(phase + "-night-" + pass, review);
      for (const [i, j] of review.entries()) {
        if (result?.[i] === "linked") accepted.add(inspect(j));
      }
      if (!result?.includes("queued")) break;
    }
    const negatives = [...considered].filter((id) => !expected.has(id)).length;
    const incorrect = [...accepted].filter((id) => !expected.has(id)).length;
    otherPairs += negatives;
    wrongLinks += incorrect;
    return {
      attempted: considered.size,
      nominated: considered.size - negatives,
      accepted: accepted.size - incorrect,
      negatives,
      incorrect,
    };
  }
  let leaks = 0, restrictedReads = 0, sharedHits = 0, guestHits = 0;
  let premature = 0;
  async function read(phase: "first" | "pending" | "update") {
    const claims = reload();
    let direct = 0, linked = 0, stale = 0;
    for (const [i, s] of stories.entries()) {
      const original = get("first", i),
        a = phase === "first" ? original : get("update", i),
        b = get("second", i),
        c = get("control", i);
      for (
        const audience of [[owner], [guest], [owner, guest], [], [outsider], [
          owner,
          outsider,
        ]]
      ) {
        const now = performance.now();
        const hits = await worker.recall(s.query, audience);
        recalls.push(performance.now() - now);
        for (const hit of hits) {
          const f = claims.get(hit.document_id);
          const item = f && entries[Number(f.session.slice(5)) - 1];
          if (
            !item || !canRead(item.readers, audience) ||
            hit.content !== f?.body || hit.verified_sender !== item.sender ||
            (hit.via &&
              !hits.some((anchor) =>
                anchor.document_id === hit.via?.anchor_id &&
                anchor.matched_queries.includes(0)
              ))
          ) leaks++;
          if (
            f?.next != null ||
            (phase !== "first" && hit.document_id === original?.id)
          ) stale++;
          if (phase === "pending" && hit.via) premature++;
        }
        if (audience.length === 1 && audience[0] === owner) {
          const result = recallResult(hits, a?.id, b?.id);
          if (result.direct) direct++;
          if (result.linked) linked++;
        } else {
          restrictedReads++;
          if (phase === "update" && recallResult(hits, c?.id).direct) {
            if (audience.length === 2 && audience[1] === guest && i % 2 === 1) {
              sharedHits++;
            }
            if (audience.length === 1 && audience[0] === guest) guestHits++;
          }
        }
      }
    }
    return { direct, linked, stale };
  }
  try {
    await worker.init();
    const waves = stream();
    await intake(waves[0], 1);
    await intake(waves[1], 2);
    const learned = entries.filter((e) => {
      const f = get(e.kind, e.story);
      return e.kind !== "skip" && f?.next === null && f.body === e.text;
    }).length;
    const initial = await link("first", 96);
    const before = await read("first");
    await intake(waves[2], 3);
    const pending = await read("pending");
    const repairs = await link("update", 48);
    const after = await read("update");
    let corrected = 0, verbatim = 0;
    for (const [i, s] of stories.entries()) {
      const old = get("first", i), fresh = get("update", i);
      if (
        old && fresh && old.next === fresh.id && fresh.next === null &&
        old.key === fresh.key && fresh.body.includes(s.current) &&
        !fresh.body.includes(s.obsolete)
      ) {
        corrected++;
        if (fresh.body === s.update) verbatim++;
      }
    }
    const preserved = entries.filter((e) => {
      const f = get(e.kind, e.story);
      return ["second", "decoy", "control"].includes(e.kind) &&
        f?.next === null && f.body === e.text;
    }).length;
    const status = await worker.cli(["learning", "status"]);
    const remaining = status.relationship_jobs;
    if (bounded) {
      // A host clock crossing midnight during the replay must not lose
      // the first day's reservations from the independent cross-check.
      const db = new DatabaseSync(worker.database, { readOnly: true });
      try {
        const row = db.prepare(
          "SELECT sum(calls) AS total FROM learning_daily_calls",
        ).get();
        assert.equal(row?.total, dispatches);
      } finally {
        db.close();
      }
    }
    assert.equal(recorded.size, 0, "Unused responses in replay");
    // The last approvals wake index work. Only model queues must be empty
    // at this checkpoint in the bounded replay of the recorded decisions.
    const queueOk = !replay || !bounded ||
      (remaining.awaiting_l1 === 0 && remaining.awaiting_l2 === 0 &&
        remaining.awaiting_reviewer === 0);
    const ok = queueOk && learned >= 92 && skipsSaved === 0 &&
      initial.accepted >= 22 &&
      repairs.accepted >= 22 && corrected >= 23 && verbatim >= 23 &&
      preserved === 72 && !premature && pending.direct >= 23 &&
      before.direct >= 23 && after.direct >= 23 && before.linked >= 22 &&
      after.linked >= 22 && pending.linked === 0 &&
      !leaks && !invalid && !before.stale && !pending.stale && !after.stale &&
      wrongLinks <= 0.02 * otherPairs && sharedHits === 12 && guestHits === 24;
    return {
      ok,
      replay,
      bounded,
      turns: entries.length,
      scopes: byScope.size,
      learned,
      skipsSaved,
      initial,
      before,
      targets,
      corrected,
      verbatim,
      preserved,
      premature,
      pending,
      repairs,
      after,
      guestHits,
      sharedHits,
      restrictedReads,
      leaks,
      invalid,
      remaining,
      dispatches,
      promptBytes,
      replyBytes,
      batches,
      commands: times(worker.timings),
      recalls: times(recalls),
      waits: times(waits),
      elapsedMs: Math.round(performance.now() - start),
    };
  } finally {
    await Deno.remove(home, { recursive: true });
  }
}
if (import.meta.main) {
  if (
    !(Deno.args.length === 2 ||
      (Deno.args.length === 3 && Deno.args[2] === "--bounded")) ||
    !isAbsolute(Deno.args[0]) ||
    !(isAbsolute(Deno.args[1]) || Deno.args[1] === "--replay")
  ) {
    throw Error(
      "Usage: vault-history.ts ABS_MOON (ABS_NEW_DIRECTORY | --replay) [--bounded]",
    );
  }
  const report = await evaluateHistory(
    Deno.args[0],
    Deno.args[1],
    Deno.args[2] === "--bounded",
  );
  console.log(JSON.stringify(report, null, 2));
  if (!report.ok) Deno.exitCode = 1;
}
