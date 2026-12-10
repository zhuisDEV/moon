// End-to-end personal webchat test on a temporary stock OpenClaw Gateway.
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { zstdDecompressSync } from "node:zlib";
import moonPlugin from "../assets/openclaw-plugin/index.js";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import { startVaultGateway } from "./vault-probe-gateway.ts";

const MODEL = "fixture-v1";
const SAVE = "Remember: The rehearsal seal is bronze.";
const FIX = "The rehearsal seal is copper.";
type Ack = {
  record: { reference: string; revision: string };
  citation: { reference: string };
};
function model() {
  let receipts: Ack[] = [], current = "";
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async (req) => {
      if (
        new URL(req.url).pathname !== "/v1/chat/completions"
      ) return new Response(null, { status: 404 });
      const b = await req.json();
      const finish = (delta: Parameters<typeof fixtureCompletion>[1]) =>
        fixtureCompletion(MODEL, delta, b.stream === true);
      // The host can request an auxiliary session title with no tools.
      if (!b.tools?.length) return finish({ content: "Rehearsal" });
      if (
        !b.tools.some((t: { function: { name: string } }) =>
          t.function.name === "moon_write"
        )
      ) return finish({ content: "Write unavailable." });
      const messages = b.messages as { role: string; content: unknown }[];
      const last = messages.findLastIndex((m) =>
        m.role === "user" && textOf(m.content).includes(current)
      );
      if (last < 0) return new Response(null, { status: 422 });
      const results = messages.slice(last + 1).filter((m) => m.role === "tool");
      if (results.length) {
        try {
          const ack = JSON.parse(textOf(results.at(-1)!.content)) as Ack;
          assert.match(ack.record.reference, /^moon:memory:[0-9a-f]{32}$/);
          assert.match(ack.record.revision, /^moon:rev:[0-9a-f]{32}$/);
          assert.match(ack.citation.reference, /^moon:evidence:[0-9a-f]{32}$/);
          assert.deepEqual(Object.keys(ack.record).sort(), [
            "reference",
            "revision",
          ]);
          assert.deepEqual(Object.keys(ack.citation), ["reference"]);
          receipts.push(ack);
        } catch {
          return finish({ content: "Write failed." });
        }
      }
      if (results.length === 2) return finish({ content: "Saved." });
      return finish({
        tool_calls: [{
          index: 0,
          id: "call_" + crypto.randomUUID(),
          type: "function",
          function: { name: "moon_write", arguments: "{}" },
        }],
      });
    },
  );
  return {
    server,
    url: "http://127.0.0.1:" + server.addr.port + "/v1",
    set(text: string) {
      current = text;
      receipts = [];
    },
    ack() {
      assert.equal(
        receipts.length,
        2,
        "Expected two model-issued write receipts",
      );
      assert.deepEqual(
        receipts[0],
        receipts[1],
        "Retry returned a different receipt",
      );
      return receipts[0];
    },
  };
}
function proxyHeaders(g: { url: string; token: string }) {
  return {
    origin: g.url,
    "x-forwarded-user": g.token + "@example.invalid",
    "x-forwarded-for": "192.0.2.45",
    "x-forwarded-proto": "https",
    "x-forwarded-host": new URL(g.url).host,
  };
}
async function personalClient(
  g: { url: string; token: string },
  launcher: string,
) {
  const { buildId, version } = JSON.parse(
    await Deno.readTextFile(join(dirname(launcher), "dist/build-info.json")),
  );
  assert(typeof buildId === "string" && typeof version === "string");
  const ws = new WebSocket(g.url.replace("http:", "ws:"), {
    headers: proxyHeaders(g),
  });
  const timeout = setTimeout(() => ws.close(), 100_000);
  ws.addEventListener("close", () => clearTimeout(timeout), { once: true });
  // The single socket is shared by RPC responses and chat completion events.
  type Frame = {
    type: string;
    id?: string;
    ok?: boolean;
    event?: string;
    payload?: {
      nonce?: string;
      ts?: number;
      key?: string;
      runId?: string;
      state?: string;
      type?: string;
      status?: string;
    };
  };
  const listeners = new Set<(f: Frame) => void>();
  ws.onmessage = (event) => {
    const f = JSON.parse(event.data);
    for (const cb of listeners) cb(f);
  };
  function wait(test: (f: Frame) => boolean) {
    return new Promise<Frame>((resolve, reject) => {
      const close = () => {
        cleanup();
        reject(new Error("Fixture browser connection closed"));
      };
      const accept = (f: Frame) => {
        if (test(f)) {
          cleanup();
          resolve(f);
        }
      };
      const cleanup = () => {
        ws.removeEventListener("close", close);
        listeners.delete(accept);
      };
      ws.addEventListener("close", close, { once: true });
      listeners.add(accept);
    });
  }
  let seq = 0;
  async function rpc(method: string, params: object) {
    const id = String(++seq),
      result = wait((f) => f.type === "res" && f.id === id);
    ws.send(JSON.stringify({ type: "req", id, method, params }));
    const f = await result;
    if (!f.ok || !f.payload) throw Error("Fixture Gateway refused " + method);
    return f.payload;
  }
  try {
    const challenge = (await wait((f) => f.event === "connect.challenge"))
      .payload!;
    assert(challenge.nonce && Number.isSafeInteger(challenge.ts));
    const { publicKey, privateKey } = generateKeyPairSync("ed25519");
    const pub = publicKey.export({ type: "spki", format: "der" }).subarray(-32),
      id = createHash("sha256").update(pub).digest("hex");
    const client = {
        id: "openclaw-control-ui",
        mode: "webchat",
        version,
        buildId,
        platform: "macos",
      },
      scopes = ["operator.read", "operator.write"];
    const sigPayload = [
      "v3",
      id,
      client.id,
      client.mode,
      "operator",
      scopes.join(","),
      String(challenge.ts),
      "",
      challenge.nonce,
      client.platform,
      "",
    ].join("|");
    const hello = await rpc("connect", {
      minProtocol: 4,
      maxProtocol: 4,
      client,
      role: "operator",
      scopes,
      caps: [],
      device: {
        id,
        publicKey: pub.toString("base64url"),
        signature: sign(null, Buffer.from(sigPayload), privateKey).toString(
          "base64url",
        ),
        signedAt: challenge.ts,
        nonce: challenge.nonce,
      },
    });
    assert.equal(hello.type, "hello-ok");
    const { key } = await rpc("sessions.create", { agentId: "main" });
    assert(key);
    return {
      close: () => ws.close(),
      async send(message: string) {
        const idempotencyKey = crypto.randomUUID();
        const complete = wait((f) =>
          f.event === "chat" && f.payload?.runId === idempotencyKey &&
          ["final", "error", "aborted"].includes(f.payload?.state ?? "")
        );
        const [accepted, event] = await Promise.all([
          rpc("chat.send", { sessionKey: key, message, idempotencyKey }),
          complete,
        ]);
        assert.equal(accepted.runId, idempotencyKey);
        assert.equal(event.payload?.state, "final");
        const settled = await rpc("agent.wait", {
          runId: idempotencyKey,
          timeoutMs: 30_000,
        });
        assert.equal(settled.status, "ok");
        return { runId: idempotencyKey, sessionKey: key };
      },
    };
  } catch (e) {
    ws.close();
    throw e;
  }
}
// Replay the real user and terminal messages persisted by the stock Gateway
// through the selected Moon callback. The advancement envelope is supplied by
// this fixture; the original input, timestamp, scope and event IDs are the
// ones used by the earlier model-issued write.
async function replayEngine(
  root: string,
  home: string,
  moon: string,
  source: { runId: string; sessionKey: string },
) {
  const storePath = join(
    root,
    "state",
    "agents",
    "main",
    "agent",
    "openclaw-agent.sqlite",
  );
  const db = new DatabaseSync(storePath, { readOnly: true });
  let entries;
  try {
    entries = db.prepare(
      `SELECT i.session_id,i.event_id,i.seq,i.message_idempotency_key,
        e.message_role,e.event_json,e.event_zstd
      FROM session_nodes s JOIN transcript_event_identities i ON i.session_id=s.current_session_id
      JOIN transcript_events e ON e.session_id=i.session_id AND e.seq=i.seq
      JOIN session_transcript_active_events a ON a.session_id=e.session_id AND a.event_seq=e.seq
      WHERE s.session_key=? AND i.event_type='message' ORDER BY i.seq`,
    ).all(source.sessionKey);
  } finally {
    db.close();
  }
  const key = source.runId + ":user";
  const first = entries.findIndex((r) =>
    r.message_role === "user" && r.message_idempotency_key === key
  );
  assert(first >= 0);
  const next = entries.findIndex((r, i) =>
    i > first && r.message_role === "user"
  );
  const turn = entries.slice(first, next < 0 ? entries.length : next);
  assert.equal(turn.at(-1)?.message_role, "assistant");
  const messages = turn.map((row) =>
    JSON.parse(
      typeof row.event_json === "string"
        ? row.event_json
        : zstdDecompressSync(row.event_zstd as Uint8Array, {
          maxOutputLength: 2_097_152,
        }).toString("utf8"),
    ).message
  );
  assert.equal(messages[0].__openclaw.senderIdentity.type, "profile");
  const sessionId = String(turn[0].session_id);
  const anchor = (row: typeof turn[number]) => ({
    agentId: "main",
    sessionId,
    sessionKey: source.sessionKey,
    storePath,
    generation: "qualification-replay",
    entryId: row.event_id,
    rawSeq: row.seq,
  });
  const args = {
    advancementKey: "qualification-replay-" + source.runId,
    sessionId,
    sessionKey: source.sessionKey,
    admission: {
      ...anchor(turn[0]),
      logicalTurnId: source.runId,
      idempotencyKey: key,
      role: "user",
    },
    terminal: anchor(turn.at(-1)!),
    messages,
  };
  let registerEngine!: () => {
    commitTurn: (params: typeof args) => Promise<{ status: string }>;
  };
  moonPlugin.register({
    config: { plugins: { slots: { contextEngine: "moon" } } },
    pluginConfig: {
      moonPath: moon,
      moonHome: home,
      mode: "lexical",
      learningEnabled: true,
      embeddingEnabled: false,
    },
    registerContextEngine(_name: string, make: typeof registerEngine) {
      registerEngine = make;
    },
    registerCompactionProvider() {},
    registerService() {},
    // The replay calls only commitTurn. No prompt hooks are part of this fixture.
    logger: { error() {} },
    runtime: {
      system: {
        async runCommandWithTimeout(
          argv: string[],
          options: { input?: string },
        ) {
          assert.equal(argv[0], moon);
          assert.equal(argv[argv.indexOf("--home") + 1], home);
          const child = new Deno.Command(moon, {
            args: argv.slice(1),
            cwd: home,
            clearEnv: true,
            stdin: "piped",
            stdout: "piped",
            stderr: "null",
          }).spawn();
          const writer = child.stdin.getWriter();
          await writer.write(new TextEncoder().encode(options.input ?? ""));
          await writer.close();
          const result = await child.output();
          return {
            code: result.code,
            stdout: new TextDecoder().decode(result.stdout),
          };
        },
      },
    },
  });
  assert.equal((await registerEngine().commitTurn(args)).status, "duplicate");
}
async function main() {
  const [node, argHost, moon, sample] = Deno.args;
  if (
    ![3, 4].includes(Deno.args.length) ||
    (sample !== undefined && !isAbsolute(sample)) ||
    ![node, argHost, moon].every((p) => p && isAbsolute(p))
  ) {
    throw Error(
      "Usage: vault-writes-probe.ts ABS_NODE ABS_OPENCLAW_MJS ABS_MOON [ABS_SYNTHETIC_AUDIT_BUNDLE]",
    );
  }
  const launcher = await Deno.realPath(argHost),
    root = await Deno.makeTempDir({ prefix: "moon-vault-writes-" });
  const home = join(root, "moon"), fixture = model();
  let gateway: Awaited<ReturnType<typeof startVaultGateway>> | undefined,
    client: Awaited<ReturnType<typeof personalClient>> | undefined;
  try {
    const plugin = join(root, "plugin");
    await Deno.mkdir(plugin);
    for (const file of ["index.js", "package.json", "openclaw.plugin.json"]) {
      await Deno.copyFile(
        resolve("assets/openclaw-plugin", file),
        join(plugin, file),
      );
    }
    gateway = await startVaultGateway({
      root,
      node,
      launcher,
      personalWebchat: true,
      config: {
        models: fixtureModels(fixture.url, MODEL),
        agents: {
          defaults: {
            model: { primary: "fixture/" + MODEL, fallbacks: [] },
            memorySearch: { enabled: false },
          },
        },
        plugins: {
          allow: ["openai", "moon"],
          load: { paths: [plugin] },
          slots: { contextEngine: "legacy", memory: "none" },
          entries: {
            moon: {
              enabled: true,
              config: {
                moonPath: moon,
                moonHome: home,
                mode: "lexical",
                learningEnabled: false,
                embeddingEnabled: false,
              },
            },
          },
        },
        tools: { profile: "messaging", alsoAllow: ["moon_write"] },
      },
    });
    client = await personalClient(gateway, launcher);
    fixture.set(SAVE);
    const savedInput = await client.send(SAVE);
    const saved = fixture.ack();
    const correction = "Correct " + saved.record.revision + ": " + FIX;
    fixture.set(correction);
    const correctedInput = await client.send(correction);
    const corrected = fixture.ack();
    assert.equal(corrected.record.reference, saved.record.reference);
    assert.notEqual(corrected.record.revision, saved.record.revision);
    assert.notEqual(corrected.citation.reference, saved.citation.reference);
    // Check a denied route with the same credentials as a successful public call.
    const invoke = (tool: string, args: object) =>
      fetch(gateway!.url + "/tools/invoke", {
        method: "POST",
        headers: {
          ...proxyHeaders(gateway!),
          "content-type": "application/json",
        },
        body: JSON.stringify({ tool, args }),
        signal: AbortSignal.timeout(20_000),
      });
    const positive = await invoke("moon_search", { query: "rehearsal seal" });
    assert.equal(positive.status, 200);
    assert.deepEqual((await positive.json()).result.details.records, []);
    const denied = await invoke("moon_write", {});
    await denied.body?.cancel();
    assert(
      [403, 404].includes(denied.status),
      "Unscoped write route must refuse access",
    );
    await replayEngine(root, home, moon, savedInput);
    await replayEngine(root, home, moon, correctedInput);
    const db = new DatabaseSync(join(home, "state", "moon.sqlite"), {
      readOnly: true,
    });
    try {
      assert.equal(
        db.prepare("SELECT COUNT(*) AS n FROM vault_write_receipts").get()?.n,
        2,
      );
      const row = db.prepare(
        "SELECT COUNT(*) AS n, COUNT(DISTINCT record_nonce) AS memories FROM vault_write_revisions",
      ).get();
      assert.equal(row?.n, 2);
      assert.equal(row?.memories, 1);
      assert.equal(
        db.prepare("SELECT COUNT(*) AS n FROM evidence_sessions").get()?.n,
        2,
      );
      assert.equal(
        db.prepare("SELECT COUNT(*) AS n FROM vault_explicit_intake").get()?.n,
        2,
      );
      assert.equal(
        db.prepare("SELECT COUNT(*) AS n FROM l1_intake_jobs").get()?.n,
        0,
      );
      if (sample) {
        const history = await new Deno.Command(moon, {
          args: [
            "--home",
            home,
            "--json",
            "vault",
            "history",
            "--reference",
            corrected.record.reference,
          ],
          cwd: root,
          clearEnv: true,
          stdout: "piped",
          stderr: "null",
        }).output();
        assert(history.success);
        const writes =
          JSON.parse(new TextDecoder().decode(history.stdout)).writes;
        assert.equal(writes.length, 2);
        const scope = writes[0].scope;
        assert(typeof scope === "string" && scope === writes[1].scope);
        for (
          const command of [
            ["audit-export", "--scope", scope, "--output", sample],
            ["audit-verify", "--scope", scope, "--bundle", sample],
          ]
        ) {
          const result = await new Deno.Command(moon, {
            args: ["--home", home, "--json", "vault", ...command],
            cwd: root,
            clearEnv: true,
            stdout: "piped",
            stderr: "null",
          }).output();
          assert(result.success, "Synthetic audit bundle failed " + command[0]);
        }
      }
    } finally {
      db.close();
    }
    console.log(JSON.stringify({
      host: gateway.version,
      engine: "legacy",
      route: "authenticated personal webchat",
      agent_write_calls: 4,
      memories: 1,
      revisions: 2,
      distinct_evidence_receipts: 2,
      engine_commit_replay: "duplicate for both original inputs",
      l1_jobs: 0,
      unscoped_write: "denied",
      public_search: "private wording withheld",
    }));
  } finally {
    client?.close();
    await gateway?.stop();
    await fixture.server.shutdown();
    await Deno.remove(root, { recursive: true });
  }
}
if (import.meta.main) await main();
