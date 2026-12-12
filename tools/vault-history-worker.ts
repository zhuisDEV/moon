// Synthetic-only worker bridge. Use the same prompts, normalization, leases,
// evidence, policy checks and writes as a detached OpenClaw job.
import assert from "node:assert/strict";
import { join } from "node:path";
import { __moonTest as t } from "../assets/openclaw-plugin/index.js";
import { runFixture, settings } from "./vault-evaluation.ts";

export const owner = "openclaw:reader-one", guest = "openclaw:reader-two";
export type Turn = {
  text: string;
  readers: string[];
  sender: string;
  at: number;
};
export type Work = {
  stage: "intake" | "propose" | "review" | "nightly";
  prompt: string;
  ids: number[];
  scope: string;
  apply: (reply: string) => Promise<string>;
};
export class HistoryWorker {
  readonly database: string;
  readonly timings: number[] = [];
  private sequence = 0;
  constructor(
    readonly binary: string,
    readonly home: string,
    private readonly bounded = false,
  ) {
    this.database = join(home, "state", "moon.sqlite");
  }
  async cli(args: string[], input = "") {
    const now = performance.now();
    try {
      return JSON.parse(
        await runFixture(this.home, this.binary, [
          "--home",
          this.home,
          "--database",
          this.database,
          "--dimensions",
          "64",
          "--json",
          ...args,
        ], input),
      );
    } catch {
      throw Error(
        "Isolated worker failed at " + args[0] + " " +
          (args[1]?.startsWith("--") ? "" : args[1] ?? ""),
      );
    } finally {
      this.timings.push(performance.now() - now);
    }
  }
  async init() {
    await this.cli(["init"]);
    // The compressed trial runs multiple simulated days in one real day.
    // Cover its full fixed envelope without changing the machine clock.
    if (this.bounded) {
      await Deno.writeTextFile(
        join(this.home, "moon.toml"),
        "[learning.daily_calls]\nintake=144\nlinks=144\nknowledge=0\nreview=192\n" +
          "[learning.l1]\nrequire_link_review=true\n[learning.l2]\nenabled=true\n",
        { createNew: true, mode: 0o600 },
      );
    }
    const cfg = await this.cli(
      this.bounded ? ["config", "show"] : ["config", "init", "--automatic"],
    );
    assert(cfg.learning.l1.require_link_review && cfg.learning.l2.enabled);
    return cfg.learning;
  }
  async admit(event: Turn): Promise<Work> {
    const id = ++this.sequence, key = id.toString(16).padStart(64, "0");
    const readers = JSON.stringify(event.readers);
    await this.cli([
      "privacy",
      "bind-room",
      "--admission-key",
      key,
      "--sender",
      event.sender,
      "--owners-json",
      readers,
      "--audience-json",
      readers,
    ]);
    const session = "turn-" + id;
    await this.cli([
      "record",
      "--queue-l1",
      "--admission-key",
      key,
      "--session-id",
      session,
      "--completed-at-ms",
      String(event.at),
    ], "User:\n" + event.text);
    const j = await this.cli([
      "learning",
      "l1-prepare",
      ...(this.bounded ? ["--worker-limit", "144"] : []),
      "--lease-ms",
      "3600000",
    ]);
    assert(
      j.status === "prepared" && j.user_text === event.text &&
        j.verified_sender === event.sender && j.session_id === session,
    );
    const related = await this.cli([
      "learning",
      "related",
      "--scope",
      j.scope,
      "--query-stdin",
      "--l1-session",
      session,
      "--l1-lease",
      j.lease_token,
      "--limit",
      "32",
      "--max-chars",
      "16000",
    ], event.text);
    const turn = {
      userText: event.text,
      transcript: "User:\n" + event.text,
      verifiedSender: j.verified_sender,
      completedAtMs: j.completed_at_ms,
    };
    const active = related.memories;
    const prompt = t.learningPrompt(
      turn,
      active,
      settings,
      related.recent_only === true,
    );
    assert(!prompt.includes(j.lease_token));
    return {
      stage: "intake",
      prompt,
      scope: j.scope,
      ids: active.map((m: { document_id: number }) => m.document_id),
      apply: async (output) => {
        let result;
        try {
          result = t.normalizeLearningBatch(
            t.parseJsonObject(output),
            turn,
            settings,
            active,
            "primary",
          );
        } catch {
          return "invalid";
        }
        const args = [
          "learning",
          "l1-apply",
          "--session-id",
          session,
          "--lease-token",
          j.lease_token,
        ];
        const data = JSON.stringify(result.proposals);
        const receipt = await this.cli(args, data);
        assert(
          receipt.status === "committed" &&
            receipt.distilled === result.proposals.length,
        );
        // Lose a receipt at a fixed interval and replay against a new process.
        if (id % 13 === 0) {
          assert.deepEqual(
            await this.cli(args, data),
            receipt,
          );
        }
        return receipt.distilled
          ? "saved"
          : result.proposed
          ? "held"
          : "skipped";
      },
    };
  }
  async pair(date?: string): Promise<Work | undefined> {
    const stage = date ? "l2" : "l1";
    const p = await this.cli([
      "learning",
      "link-prepare",
      ...(this.bounded ? ["--worker-limit", date ? "192" : "144"] : []),
      "--stage",
      stage,
      "--lease-ms",
      "3600000",
      ...(date ? ["--occurrence", date, "--limit", "8"] : []),
    ]);
    if (p.status === "idle") return;
    assert(p.status === "prepared" && p.left.scope === p.right.scope);
    const review = p.phase === "review", compact = !date || review;
    const prompt = t.linkPrompt(p, stage, compact);
    assert(!prompt.includes(p.lease_token));
    return {
      stage: review ? "review" : date ? "nightly" : "propose",
      ids: [p.left.doc_id, p.right.doc_id],
      scope: p.left.scope,
      prompt,
      apply: async (output) => {
        const lease = [
          "--job-id",
          String(p.job_id),
          "--lease-token",
          p.lease_token,
        ];
        let proposed;
        try {
          proposed = t.linkProposal(output, p, review, compact);
        } catch {
          await this.cli(["learning", "link-fail", ...lease]);
          return "invalid";
        }
        const decision = review
          ? { ...proposed, proposal_hash: p.proposal_hash }
          : proposed;
        const receipt = await this.cli([
          "learning",
          review ? "link-review" : "link-propose",
          ...lease,
          ...(date ? [] : ["--require-review"]),
        ], JSON.stringify(decision));
        assert(
          receipt.status !== "linked" ||
            review && proposed.decision === "accept",
        );
        return receipt.status as string;
      },
    };
  }
  async recall(text: string, readers: string[]) {
    const packet = await this.cli([
      "recall-candidates",
      "--mode",
      "lexical",
      "--audience-json",
      JSON.stringify(readers),
    ], JSON.stringify([{ text, temporal: false }]));
    const hits: {
      document_id: number;
      content: string;
      verified_sender: string | null;
      matched_queries: number[];
      via?: { anchor_id: number };
      previous: unknown[];
      citations: unknown[];
    }[] = packet.candidates;
    assert(hits.every((h) => !h.previous.length && !h.citations.length));
    return hits;
  }
}
