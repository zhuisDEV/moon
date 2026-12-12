// The default preflight exits before turn/start. The paid path uses a fixed
// synthetic dialogue, a single native process and a fresh six-request ledger.
import { dirname, isAbsolute, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  accountMode,
  advertisedModel,
  binaryVersion,
  ProbeError,
  reviewedServers,
  RpcClient,
  safeFailure,
  smokeTurn,
  verifyNativeGlobalInstructions,
} from "./probe-codex-route.ts";
import {
  guest,
  HistoryWorker,
  owner,
  type Work,
} from "./vault-history-worker.ts";

const MODEL = "gpt-6-astra", VERSION = "0.175.0";
const dialogue = [
  "The Juniper Dock workshop (JW8046) meets on Tuesday mornings.",
  "杜松码头工作坊（Juniper Dock workshop）的签到处在东侧玻璃门旁。",
  "Could you check whether JW8046 has any new notices?",
  "The Juniper Dock workshop (JW8046) now meets on Thursday mornings.",
];
export class TrialLimit {
  private count = 0;
  constructor(
    private readonly ledger?: string,
    private readonly write = Deno.writeTextFile,
  ) {}
  async reserve() {
    if (!this.ledger) throw new ProbeError("preflight_ready");
    if (this.count >= 6) throw new ProbeError("trial_limit");
    await this.write(
      join(this.ledger, "attempt-" + (++this.count)),
      "reserved\n",
      { mode: 0o600, createNew: true },
    );
  }
}
function requireCheck(condition: unknown, code: string): asserts condition {
  if (!condition) throw new ProbeError(code);
}
export async function runNativeTrial(args: string[]) {
  const [moon, bin, home, option, ledger] = args;
  const run = option === "--allow-account-credits";
  requireCheck(
    (args.length === 3 || args.length === 5 && run && isAbsolute(ledger)) &&
      [moon, bin, home].every(isAbsolute),
    "invalid_arguments",
  );
  requireCheck(
    await binaryVersion(bin) === VERSION,
    "native_version_requires_review",
  );
  const root = await Deno.makeTempDir({ prefix: "moon-astra-" });
  const cwd = await Deno.realPath(root);
  const calls: Record<string, unknown>[] = [];
  const summary = {
    version: VERSION,
    model: MODEL,
    preflight: !run,
    attempts: 0,
    nativeGlobalInstructions: false,
    calls,
    status: "incomplete",
    initial: false,
    companion: false,
    abstain: false,
    correction: false,
    beforeReview: false,
    graph: false,
    denials: 0,
  };
  let client: RpcClient | undefined;
  try {
    const worker = new HistoryWorker(moon, cwd), cfg = await worker.init();
    for (const [stage, effort] of [[cfg.l1, "low"], [cfg.l2, "xhigh"]]) {
      requireCheck(
        stage.enabled && stage.model === "openai/" + MODEL &&
          stage.reasoning === effort && !stage.fallback_model,
        "worker_route_changed",
      );
    }
    const nativeHome = await Deno.realPath(home);
    client = new RpcClient(new Deno.Command(bin, {
      args: [
        "app-server",
        "--listen",
        "stdio://",
        "-c",
        "features.hooks=false",
        "-c",
        "features.memories=false",
        "-c",
        "features.plugins=false",
        "-c",
        "features.multi_agent=false",
        "-c",
        "features.shell_tool=false",
        "-c",
        "project_doc_max_bytes=0",
        "-c",
        'web_search="disabled"',
      ],
      cwd,
      clearEnv: true,
      env: {
        HOME: cwd,
        CODEX_HOME: nativeHome,
        PATH: [dirname(bin), "/usr/bin", "/bin"].join(":"),
      },
      stdin: "piped",
      stdout: "piped",
      stderr: "piped",
    }).spawn());
    const rpc = client;
    await rpc.request("initialize", {
      clientInfo: { name: "moon_worker_trial", version: "1" },
      capabilities: { experimentalApi: true },
    });
    await rpc.notify("initialized");
    requireCheck(
      accountMode(
        await rpc.request("account/read", { refreshToken: false }),
      ) === "chatgpt",
      "native_account_required",
    );
    const model = advertisedModel(
      await rpc.request("model/list", { includeHidden: true, limit: 100 }),
      MODEL,
    );
    requireCheck(
      ["low", "xhigh"].every((e) => model?.supported_reasoning.includes(e)),
      "missing_model_or_effort",
    );
    const servers = await reviewedServers(rpc, cwd);
    const global = await verifyNativeGlobalInstructions(nativeHome);
    if (run) await Deno.mkdir(ledger, { mode: 0o700 });
    const limit = new TrialLimit(run ? ledger : undefined);
    const judge = async (job: Work, label: string) => {
      const config = job.stage === "review" ? cfg.l2 : cfg.l1;
      let answer = "";
      const result = await smokeTurn(
        rpc,
        cwd,
        MODEL,
        config.reasoning,
        servers,
        config.timeout_ms,
        global,
        {
          prompt: job.prompt,
          collect: (text) => {
            answer = text;
          },
          beforeDispatch: (loaded) => {
            summary.nativeGlobalInstructions ||= loaded;
            return limit.reserve();
          },
        },
      );
      const outcome = await job.apply(answer);
      calls.push({
        stage: label,
        effort: result.effort,
        ms: result.latency_ms,
        usage: result.token_usage,
        outcome,
      });
      return outcome;
    };
    const intake = [];
    for (const [i, text] of dialogue.entries()) {
      const item = await worker.admit({
        text,
        sender: owner,
        readers: [owner],
        at: 1700000000000 + [0, 2, 4, 17][i] * 86400000,
      });
      const status = await judge(
        item,
        ["initial", "companion", "question", "correction"][i],
      );
      intake.push(status);
      if (status === "invalid") throw new ProbeError("invalid_intake_output");
    }
    summary.initial = intake[0] === "saved";
    summary.companion = intake[1] === "saved";
    summary.abstain = intake[2] === "skipped";
    const db = new DatabaseSync(worker.database, { readOnly: true });
    try {
      const rows = db.prepare(
        `SELECT d.id,d.body,p.body AS old FROM memory_heads h
      JOIN documents d ON d.id=h.document_id LEFT JOIN memory_items m ON m.superseded_by=d.id
      LEFT JOIN documents p ON m.document_id=p.id`,
      ).all();
      const subject = rows.find((r) =>
        typeof r.body === "string" && r.body.includes("Thursday") &&
        !r.body.includes("Tuesday") && typeof r.old === "string" &&
        r.old.includes("Tuesday")
      );
      const peer = rows.find((r) =>
        typeof r.body === "string" && r.body.includes("玻璃门")
      );
      summary.correction = !!subject && rows.length === 2;
      requireCheck(
        subject && peer && summary.initial && summary.companion &&
          summary.correction && summary.abstain,
        "intake_miss",
      );
      const proposal = await worker.pair();
      requireCheck(
        proposal && proposal.ids.includes(Number(subject.id)) &&
          proposal.ids.includes(Number(peer.id)),
        "discovery_miss",
      );
      requireCheck(
        await judge(proposal, "proposal") === "queued",
        "proposal_miss",
      );
      const lookup = () => worker.recall("JW8046", [owner]);
      const pending = await lookup();
      summary.beforeReview = pending.length === 1 &&
        pending[0].document_id === subject.id;
      requireCheck(summary.beforeReview, "unreviewed_or_missing_fact");
      const review = await worker.pair("2026-12-12");
      requireCheck(review?.stage === "review", "missing_review");
      requireCheck(await judge(review, "review") === "linked", "review_miss");
      const hits = await lookup();
      summary.graph = hits.some((h) =>
        h.document_id === peer.id && h.matched_queries.length === 0 &&
        h.via?.anchor_id === subject.id
      );
      for (const readers of [[], [guest], [owner, guest]]) {
        requireCheck(
          (await worker.recall("JW8046", readers)).length === 0,
          "disclosure",
        );
        summary.denials++;
      }
      requireCheck(summary.graph, "graph_miss");
      summary.status = "pass";
    } finally {
      db.close();
    }
  } catch (e) {
    if (
      !run && e instanceof ProbeError && e.code === "preflight_ready" &&
      client?.turnAttempts === 0
    ) summary.status = "ready";
    else Object.assign(summary, safeFailure(e));
  } finally {
    summary.attempts = client?.turnAttempts ?? 0;
    try {
      await client?.close();
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  }
  return summary;
}
if (import.meta.main) {
  try {
    const report = await runNativeTrial(Deno.args);
    console.log(JSON.stringify(report, null, 2));
    if (!["ready", "pass"].includes(report.status)) Deno.exitCode = 1;
  } catch (e) {
    console.error(JSON.stringify(safeFailure(e)));
    Deno.exitCode = 1;
  }
}
