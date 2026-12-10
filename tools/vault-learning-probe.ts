// Exercise detached L1 recovery on stock OpenClaw with a local scripted model.
import assert from "node:assert/strict";
import { isAbsolute, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import { postVaultGateway, startVaultGateway } from "./vault-probe-gateway.ts";

const switching = Deno.args[0] === "--switch";
const args = switching ? Deno.args.slice(1) : Deno.args;
const [node, launcher, binary] = args;
if (args.length !== 3 || ![node, launcher, binary].every(isAbsolute)) {
  throw new Error(
    "Usage: vault-learning-probe.ts [--switch] ABS_NODE ABS_OPENCLAW_MJS ABS_MOON",
  );
}
const root = await Deno.makeTempDir({ prefix: "moon-vault-learning-" });
const home = join(root, "vault"), database = join(home, "state", "moon.sqlite");
const owner = "openclaw:fixture-learner", admission = "a".repeat(64);
const words =
  "The monthly telescope calibration uses a saffron reference tile.";
const question = "What is three plus four?";
let unavailable = true, failedCalls = 0, learnedCalls = 0, ordinaryCalls = 0;
const model = "local-fixture";
const fixture = Deno.serve(
  { hostname: "127.0.0.1", port: 0, onListen() {} },
  async (request) => {
    if (
      new URL(request.url).pathname !== "/v1/chat/completions" ||
      request.method !== "POST"
    ) return new Response(null, { status: 404 });
    const body = await request.json();
    assert.equal(body.model, model);
    const text = body.messages.map((m: { content: unknown }) =>
      textOf(m.content)
    ).join("\n");
    if (
      text.includes("Verified source speaker: " + owner) && text.includes(words)
    ) {
      if (unavailable) {
        failedCalls++;
        return Response.json({
          error: { message: "Synthetic inference failure." },
        }, { status: 400 });
      }
      learnedCalls++;
      return fixtureCompletion(model, {
        content: JSON.stringify({
          eligible: true,
          memories: [{
            canonical_key: "observatory:calibration",
            kind: "fact",
            content: words,
            evidence_quote: words,
            importance: 0.9,
            confidence: 0.99,
            supersedes_document_id: null,
          }],
        }),
      }, body.stream === true);
    }
    if (text.includes(question) && !text.includes(words)) {
      ordinaryCalls++;
      return fixtureCompletion(
        model,
        { content: "Seven." },
        body.stream === true,
      );
    }
    return new Response(null, { status: 422 });
  },
);

async function cli(args: string[], input?: string) {
  const child = new Deno.Command(binary, {
    args: [
      "--home",
      home,
      "--database",
      database,
      "--dimensions",
      "64",
      "--json",
      ...args,
    ],
    clearEnv: true,
    cwd: root,
    stdin: "piped",
    stdout: "piped",
    stderr: "null",
  }).spawn();
  const writer = child.stdin.getWriter();
  if (input) await writer.write(new TextEncoder().encode(input));
  await writer.close();
  const r = await child.output();
  assert(r.success, "Fixture Moon command failed: " + args[0]);
  return JSON.parse(new TextDecoder().decode(r.stdout));
}
async function waitFor(test: () => Promise<boolean>, name: string) {
  const deadline = Date.now() + 45000;
  while (Date.now() < deadline) {
    if (await test()) return;
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error("Timed out waiting for " + name);
}
const profile = join(root, "switch-profile");
const start = (name: string, engine: "legacy" | "moon" = "legacy") =>
  startVaultGateway({
    root: switching ? profile : join(root, name),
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
      tools: { profile: "messaging" },
      models: fixtureModels(
        "http://127.0.0.1:" + fixture.addr.port + "/v1",
        model,
      ),
      plugins: {
        allow: ["openai", "moon"],
        load: { paths: [resolve("assets/openclaw-plugin")] },
        slots: { contextEngine: engine, memory: "none" },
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
              learningTimeoutMs: 8000,
            },
          },
        },
      },
    },
  });
type Gateway = Awaited<ReturnType<typeof start>>;
const privateControl = "Wisteria private compass setting.";
const publicControl = "The public fixture uses a vermilion compass.";
async function seedControl(principal: string) {
  const key = "b".repeat(64);
  await cli([
    "privacy",
    "bind-room",
    "--admission-key",
    key,
    "--sender",
    owner,
    "--owners-json",
    principal,
    "--audience-json",
    principal,
  ]);
  await cli([
    "record",
    "--explicit-write",
    "--admission-key",
    key,
    "--session-id",
    "switch-control",
    "--completed-at-ms",
    "50",
  ], "User:\nRemember: " + privateControl);
  const ack = await cli(
    ["vault", "write"],
    JSON.stringify({
      admission_key: key,
      text: privateControl,
      evidence_quote: privateControl,
      expected_revision: null,
    }),
  );
  const history = await cli([
    "vault",
    "history",
    "--reference",
    ack.record.reference,
  ]);
  assert.equal(history.writes[0].revision, ack.record.revision);
  assert.equal(history.writes[0].citation.reference, ack.citation.reference);
  await cli(
    ["privacy", "publish", "--actor", owner, "--kind", "fact"],
    publicControl,
  );
  const pub = await cli(["vault", "search"], "vermilion");
  return { ack, history, publication: pub.records[0].reference as string };
}
async function checkControl(
  gw: Gateway,
  c: Awaited<ReturnType<typeof seedControl>>,
  engine: string,
) {
  const configPath = join(profile, "state", "openclaw.json");
  const probe = await new Deno.Command(node, {
    args: [
      launcher,
      "gateway",
      "call",
      "config.get",
      "--url",
      gw.url.replace("http:", "ws:"),
      "--token",
      gw.token,
      "--params",
      "{}",
      "--json",
    ],
    cwd: profile,
    clearEnv: true,
    env: {
      HOME: profile,
      OPENCLAW_HOME: profile,
      OPENCLAW_STATE_DIR: join(profile, "state"),
      OPENCLAW_CONFIG_PATH: configPath,
      OPENCLAW_NO_RESPAWN: "1",
      OPENCLAW_NO_AUTO_UPDATE: "1",
    },
    stdout: "piped",
    stderr: "null",
  }).output();
  assert(probe.success, "Isolated Gateway config.get failed");
  const runtime = JSON.parse(new TextDecoder().decode(probe.stdout));
  assert.equal(
    (runtime.config ?? runtime.resolved).plugins.slots.contextEngine,
    engine,
  );
  assert.deepEqual(
    await cli(["vault", "history", "--reference", c.ack.record.reference]),
    c.history,
  );
  async function tool(name: string, args: object) {
    return (await postVaultGateway(
      gw,
      "/tools/invoke",
      { tool: name, args },
      () => "switch fixture",
    )).result.details;
  }
  const pub = await tool("moon_read", { reference: c.publication });
  assert.equal(pub.record.text, publicControl);
  const priv = await tool("moon_search", { query: "wisteria" });
  assert.deepEqual(priv.records, []);
}
async function startSwitchedEngine(
  previous: string,
  next: "legacy" | "moon",
) {
  // Keep the complete Gateway state and the Moon vault. Save the previous
  // generated config so startVaultGateway can create the next one exclusively.
  await Deno.rename(
    join(profile, "state", "openclaw.json"),
    join(profile, "state", "previous-" + previous + ".json"),
  );
  return await start(previous + "-to-" + next, next);
}
let gateway: Gateway | undefined;
try {
  const principal = JSON.stringify([owner]);
  await cli(["init"]);
  const control = switching ? await seedControl(principal) : null;
  await cli([
    "privacy",
    "bind-room",
    "--admission-key",
    admission,
    "--sender",
    owner,
    "--owners-json",
    principal,
    "--audience-json",
    principal,
  ]);
  const record = [
    "record",
    "--queue-l1",
    "--admission-key",
    admission,
    "--session-id",
    "gateway-l1-recovery",
    "--completed-at-ms",
    "100",
  ];
  assert.equal((await cli(record, "User:\n" + words)).changed, true);
  assert.equal((await cli(record, "User:\n" + words)).changed, false);
  gateway = await start("first");
  if (control) await checkControl(gateway, control, "legacy");
  await waitFor(
    async () =>
      failedCalls > 0 &&
      (await cli(["learning", "status"])).l1_jobs.retry_pending === 1,
    "durable retry",
  );
  const answer = await postVaultGateway(gateway, "/v1/chat/completions", {
    model: "openclaw",
    messages: [{ role: "user", content: question }],
  }, () => "ordinary fixture");
  assert.equal(answer.choices[0].message.content, "Seven.");
  await gateway.stop();
  gateway = undefined;
  unavailable = false;
  await waitFor(
    async () => (await cli(["learning", "status"])).l1_jobs.pending === 1,
    "retry backoff",
  );
  assert.equal(learnedCalls, 0);
  gateway = switching
    ? await startSwitchedEngine("legacy", "moon")
    : await start("restarted");
  if (control) await checkControl(gateway, control, "moon");
  await waitFor(
    async () => (await cli(["learning", "status"])).l1_jobs.committed === 1,
    "committed L1 job",
  );
  assert.equal((await cli(record, "User:\n" + words)).changed, false);
  if (control) {
    const db = new DatabaseSync(database, { readOnly: true });
    const capture = () =>
      db.prepare(
        `SELECT e.id AS evidence_id, c.id AS citation_id,c.memory_document_id,c.start_byte,c.end_byte,
      c.quote,a.sender,a.owners_json,j.status FROM evidence_sessions e JOIN evidence_admissions b ON b.evidence_id=e.id
      JOIN privacy_admissions a ON a.admission_key=b.admission_key JOIN memory_citations c ON c.evidence_session_id=e.id
      JOIN l1_intake_jobs j ON j.evidence_id=e.id WHERE e.session_id='gateway-l1-recovery'`,
      ).all();
    try {
      const done = capture();
      assert.equal(done.length, 1);
      assert.equal(done[0].quote, words);
      assert.equal(done[0].status, "committed");
      assert.equal(done[0].sender, owner);
      assert.equal(done[0].owners_json, principal);
      await gateway.stop();
      gateway = undefined;
      gateway = await startSwitchedEngine("moon", "legacy");
      await checkControl(gateway, control, "legacy");
      assert.equal((await cli(record, "User:\n" + words)).changed, false);
      assert.deepEqual(capture(), done);
    } finally {
      db.close();
    }
  }
  const db = new DatabaseSync(database, { readOnly: true });
  try {
    for (
      const table of [
        "evidence_sessions",
        "l1_intake_jobs",
        "memory_items",
        "memory_citations",
        "embedding_queue",
      ]
    ) {
      assert.equal(
        db.prepare("SELECT count(*) AS n FROM " + table).get()!.n,
        1 +
          (control
            ? ({
              "evidence_sessions": 1,
              "l1_intake_jobs": 0,
              "memory_items": 2,
              "memory_citations": 1,
              "embedding_queue": 2,
            } as Record<string, number>)[table]
            : 0),
        table,
      );
    }
    assert.equal(
      db.prepare(
        "SELECT c.quote FROM memory_citations c JOIN evidence_sessions e ON e.id=c.evidence_session_id WHERE e.session_id='gateway-l1-recovery'",
      ).get()!.quote,
      words,
    );
  } finally {
    db.close();
  }
  assert.equal(ordinaryCalls, 1);
  assert.equal(learnedCalls, 1);
  console.log(
    JSON.stringify({
      host: gateway.version,
      context_engine: "legacy",
      ...(control
        ? {
          same_profile_engine_sequence: ["legacy", "moon", "legacy"],
          pending_job_resumed: true,
          stable_record_and_citation_ids: true,
          private_wording_withheld: true,
          public_original_visible: true,
          one_evidence_and_one_completion_for_retried_intake: true,
        }
        : {}),
      failed_model_requests: failedCalls,
      ordinary_answers: ordinaryCalls,
      successful_extractions: learnedCalls,
      evidence: control ? 2 : 1,
      memories: control ? 3 : 1,
      citations: control ? 2 : 1,
      queued_embeddings: control ? 3 : 1,
    }),
  );
} finally {
  await gateway?.stop();
  await fixture.shutdown();
  await Deno.remove(root, { recursive: true });
}
