// Stock OpenClaw admits both personal messages. Only the installed engine's
// own commitTurn callback may record evidence and queue work in this probe.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { isAbsolute, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import { personalClient } from "./vault-personal-client.ts";
import { startVaultGateway } from "./vault-probe-gateway.ts";

export const facts = [
  "The ZX91 survey uses the ivory calibration marker.",
  "象牙校准标记每年七月复检。",
];
const model = "intake-fixture";
export const workerModel = "graph-pilot";

export async function captureTurns(
  node: string,
  launcher: string,
  binary: string,
  root: string,
) {
  assert([node, launcher, binary, root].every(isAbsolute));
  const home = join(root, "vault"),
    database = join(home, "state", "moon.sqlite");
  await Deno.mkdir(home, { mode: 0o700 });
  const init = await new Deno.Command(binary, {
    args: [
      "--home",
      home,
      "--database",
      database,
      "--dimensions",
      "64",
      "--json",
      "init",
    ],
    clearEnv: true,
    cwd: root,
    stdout: "null",
    stderr: "null",
  }).output();
  assert(init.success, "Could not initialise isolated Moon vault");
  const host = await Deno.makeTempDir({ dir: root, prefix: "intake-gateway-" });
  let gateway: Awaited<ReturnType<typeof startVaultGateway>> | undefined;
  let client: Awaited<ReturnType<typeof personalClient>> | undefined;
  let replies = 0, unexpected = 0;
  const nonce = "/" + crypto.randomUUID() + "/v1";
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async (request) => {
      if (
        request.method !== "POST" ||
        new URL(request.url).pathname !== nonce + "/chat/completions"
      ) {
        return new Response(null, { status: 404 });
      }
      const body = await request.json();
      const messages = body.messages as { role: string; content: unknown }[];
      // OpenClaw may append a second user-role block of runtime instructions.
      // Each request must be the foreground assistant replying to the next fact.
      if (
        body.model === model && body.tools?.length && replies < facts.length &&
        messages.some((m) =>
          m.role === "user" && textOf(m.content).includes(facts[replies])
        )
      ) {
        replies++;
      } else {
        unexpected++;
        return new Response(null, { status: 422 });
      }
      return fixtureCompletion(
        model,
        { content: "Acknowledged." },
        body.stream === true,
      );
    },
  );
  try {
    gateway = await startVaultGateway({
      root: host,
      readyTimeoutMs: 180_000,
      node,
      launcher,
      personalWebchat: true,
      config: {
        models: fixtureModels(
          "http://127.0.0.1:" + server.addr.port + nonce,
          model,
        ),
        agents: {
          defaults: {
            model: { primary: "fixture/" + model, fallbacks: [] },
            memorySearch: { enabled: false },
          },
        },
        plugins: {
          allow: ["openai", "moon"],
          load: {
            paths: [
              fileURLToPath(
                new URL("../assets/openclaw-plugin/", import.meta.url),
              ),
            ],
          },
          slots: { contextEngine: "moon", memory: "none" },
          entries: {
            moon: {
              enabled: true,
              hooks: {
                allowConversationAccess: true,
                allowPromptModification: true,
              },
              config: {
                moonPath: binary,
                moonHome: home,
                dimensions: 64,
                mode: "lexical",
                automaticRecall: false,
                learningEnabled: true,
                embeddingEnabled: false,
              },
            },
          },
        },
        tools: { profile: "messaging" },
      },
    });
    client = await personalClient(gateway, launcher, {
      // A named session does not need a separate title-generation call.
      displayName: "Synthetic intake",
      timeoutMs: 180_000,
    });
    const agent = new DatabaseSync(
      join(host, "state", "agents", "main", "agent", "openclaw-agent.sqlite"),
      { readOnly: true },
    );
    const db = new DatabaseSync(database, { readOnly: true });
    try {
      const session = agent.prepare(
        `SELECT created_actor_id, current_session_id FROM session_nodes
        WHERE session_key=? AND entry_valid=1 AND created_via='operator' AND created_actor_type='human'`,
      ).get(client.sessionKey);
      assert(
        session && typeof session.current_session_id === "string",
        "Expected an active personal session",
      );
      const profile = session.created_actor_id;
      assert(
        typeof profile === "string" &&
          /^[a-zA-Z0-9._:-]{1,128}$/.test(profile) &&
          profile !== "gateway-owner",
        "Expected Gateway-minted personal profile",
      );
      await Deno.writeTextFile(
        join(home, "moon.toml"),
        `[master]\nprofile_id = "${profile}"\n[learning.l1]\nmodel="fixture/${workerModel}"\nreasoning="off"\ntimeout_ms=180000\nfallback_enabled=false\n[learning.l2]\nenabled=false\n`,
        { createNew: true, mode: 0o600 },
      );
      const runs = [];
      for (const fact of facts) {
        runs.push(await client.send(fact));
      }
      const count = () =>
        Number(db.prepare("SELECT count(*) AS n FROM l1_intake_jobs").get()?.n);
      const deadline = Date.now() + 10_000;
      while (count() !== facts.length && Date.now() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 150));
      }
      const active = agent.prepare(
        `SELECT COUNT(*) AS n FROM transcript_event_identities i
        JOIN session_transcript_active_events a ON a.session_id=i.session_id AND a.event_seq=i.seq
        WHERE i.session_id=? AND i.message_idempotency_key IN (?,?)`,
      ).get(session.current_session_id, ...runs.map((r) => r.runId + ":user"))
        ?.n;
      const admissions = db.prepare(
        "SELECT count(*) AS n FROM privacy_admissions",
      ).get()?.n;
      const entries = db.prepare(
        `SELECT d.body, b.admission_key, p.sender, p.owners_json,
        p.audience_json, j.status, j.attempts, e.session_id
        FROM evidence_sessions e JOIN documents d ON d.id=e.document_id
        JOIN evidence_admissions b ON b.evidence_id=e.id
        JOIN privacy_admissions p USING(admission_key)
        JOIN l1_intake_jobs j ON j.evidence_id=e.id
        WHERE p.sender_kind='human' AND e.redactions=0`,
      ).all();
      assert(
        active === 2 && admissions === 2 && entries.length === 2 &&
          count() === 2,
        `Gateway intake failed (active=${active}, bound=${admissions}, queued=${entries.length}, replies=${replies}, unexpected=${unexpected})`,
      );
      const owner = "openclaw:" + profile;
      for (const [index, run] of runs.entries()) {
        const key = createHash("sha256").update(
          JSON.stringify([
            "main",
            session.current_session_id,
            run.sessionKey,
            run.runId + ":user",
          ]),
        ).digest("hex");
        const row = entries.find((entry) => entry.admission_key === key);
        assert(
          row && row.sender === owner && row.body === "User:\n" + facts[index],
        );
        assert(String(row.session_id).startsWith("openclaw:accepted:"));
        assert(
          row.owners_json === JSON.stringify([owner]) &&
            row.audience_json === row.owners_json,
        );
        assert(row.status === "pending" && row.attempts === 0);
      }
      assert.equal(replies, facts.length);
      assert.equal(unexpected, 0);
      return {
        host: gateway.version,
        engine: "moon",
        automatic_recall: false,
        replies,
        unexpected,
        admitted: entries.length,
        l1_jobs: count(),
      };
    } finally {
      db.close();
      agent.close();
    }
  } finally {
    client?.close();
    await gateway?.stop();
    await server.shutdown();
    await Deno.remove(host, { recursive: true });
  }
}

if (import.meta.main) {
  const [node, launcher, binary] = Deno.args;
  if (Deno.args.length !== 3 || !Deno.args.every(isAbsolute)) {
    throw Error(
      "Usage: vault-intake-probe.ts ABS_NODE ABS_OPENCLAW_MJS ABS_MOON",
    );
  }
  const root = await Deno.makeTempDir({ prefix: "moon-intake-probe-" });
  try {
    console.log(
      JSON.stringify(
        await captureTurns(node, await Deno.realPath(launcher), binary, root),
      ),
    );
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}
