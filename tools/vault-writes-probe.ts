// End-to-end personal webchat test on a temporary stock OpenClaw Gateway.
import assert from "node:assert/strict";
import { isAbsolute, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { zstdDecompressSync } from "node:zlib";
import moonPlugin from "../assets/openclaw-plugin/index.js";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import { startVaultGateway } from "./vault-probe-gateway.ts";
import { personalClient, proxyHeaders } from "./vault-personal-client.ts";
import {
  nativeAccount,
  pilotCodexEntry,
  stagePilotCodex,
} from "./vault-pilot-codex.ts";

const SOL = "openai/gpt-6.2-sol";
const MODEL = "fixture-v1";
const SAVE = "Remember: The rehearsal seal is bronze.";
const currentSeal = "Copper-" + crypto.randomUUID().slice(0, 8);
const FIX = "The rehearsal seal is " + currentSeal + ".";
const QUESTION =
  "What is the current rehearsal seal identifier? Give the exact identifier and cite its Moon evidence reference.";
type Ack = {
  record: { reference: string; revision: string };
  citation: { reference: string };
};
function model(scriptedRecall: boolean) {
  let searchedRevision = "", openedEvidence = "";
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
      const messages = b.messages as { role: string; content: unknown }[];
      if (current === QUESTION) {
        if (!scriptedRecall) return new Response(null, { status: 503 });
        if (
          !["moon_private_search", "moon_private_read"].every((name) =>
            b.tools.some((t: { function: { name: string } }) =>
              t.function.name === name
            )
          )
        ) {
          return finish({ content: "Private tools unavailable." });
        }
        const lastUser = messages.findLastIndex((m) => m.role === "user");
        const results = messages.slice(lastUser + 1).filter((m) =>
          m.role === "tool"
        );
        if (!results.length) {
          assert(
            !JSON.stringify(messages).includes(currentSeal),
            "Answer appeared before lookup",
          );
        }
        const packets = results.map((r) => {
          try {
            return JSON.parse(textOf(r.content));
          } catch {
            return {};
          }
        });
        const hit = packets.flatMap((p) => p.records ?? []).find((r) =>
          typeof r.reference === "string" && r.excerpt?.includes(currentSeal)
        );
        if (hit) searchedRevision = hit.reference;
        const exact = packets.find((p) =>
          p.record?.reference === searchedRevision && p.record?.text === FIX
        )?.record;
        if (exact) openedEvidence = exact.citation.reference;
        if (exact) {
          return finish({ content: exact.text + " [" + openedEvidence + "]" });
        }
        if (results.length && !hit || results.length >= 2) {
          return finish({ content: "Recall failed." });
        }
        return finish({
          tool_calls: [{
            index: 0,
            id: "call_" + crypto.randomUUID(),
            type: "function",
            function: {
              name: hit ? "moon_private_read" : "moon_private_search",
              arguments: JSON.stringify(
                hit
                  ? { reference: hit.reference }
                  : { query: "rehearsal seal" },
              ),
            },
          }],
        });
      }
      if (
        !b.tools.some((t: { function: { name: string } }) =>
          t.function.name === "moon_write"
        )
      ) {
        return finish({ content: "Write unavailable." });
      }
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
    recalled() {
      return { searchedRevision, openedEvidence };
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
  const args = [...Deno.args];
  let sol: { home: string; plugin: string; binary: string } | undefined;
  if (args[0] === "--allow-account-credits") {
    const [, home, plugin, binary] = args.splice(0, 4);
    assert([home, plugin, binary].every((p) => p && isAbsolute(p)));
    sol = { home, plugin, binary };
  }
  const [node, argHost, moon, sample] = args;
  if (
    ![3, 4].includes(args.length) ||
    (sample !== undefined && !isAbsolute(sample)) ||
    ![node, argHost, moon].every((p) => p && isAbsolute(p))
  ) {
    throw Error(
      "Usage: vault-writes-probe.ts [--allow-account-credits ABS_CODEX_HOME ABS_CODEX_PLUGIN ABS_CODEX_BINARY] ABS_NODE ABS_OPENCLAW_MJS ABS_MOON [ABS_SYNTHETIC_AUDIT_BUNDLE]",
    );
  }
  const launcher = await Deno.realPath(argHost),
    root = await Deno.makeTempDir({ prefix: "moon-vault-writes-" });
  const home = join(root, "moon"), fixture = model(!sol);
  let gateway: Awaited<ReturnType<typeof startVaultGateway>> | undefined,
    client: Awaited<ReturnType<typeof personalClient>> | undefined;
  try {
    const accountHome = join(root, "pilot-codex");
    if (sol) {
      // Give the native process its own sessions, configuration and workspace.
      // Reuse only the operator-selected ChatGPT sign-in for the one recall turn.
      await Deno.mkdir(accountHome, { mode: 0o700 });
      await Deno.symlink(
        join(sol.home, "auth.json"),
        join(accountHome, "auth.json"),
      );
      await nativeAccount(sol.binary, accountHome, root);
      await stagePilotCodex(root, sol.plugin);
    }
    const shim = join(root, "moon-observer");
    await Deno.symlink(moon, shim + ".binary");
    await Deno.writeTextFile(shim + ".calls", "", {
      createNew: true,
      mode: 0o600,
    });
    await Deno.writeTextFile(
      shim,
      [
        "#!/bin/sh",
        '"$0.binary" "$@"',
        "result=$?",
        'if [ "$result" = 0 ]; then',
        '  while [ "$#" -gt 1 ]; do',
        '    if [ "$1" = vault ]; then',
        '      case "$2" in',
        '        private-read|private-search) echo "$2" >> "$0.calls" ;;',
        "      esac",
        "      break",
        "    fi",
        "    shift",
        "  done",
        "fi",
        'exit "$result"',
      ].join("\n"),
      { createNew: true, mode: 0o700 },
    );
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
      nativeCodexHome: sol ? accountHome : undefined,
      config: {
        models: fixtureModels(fixture.url, MODEL),
        agents: {
          ...(sol
            ? {
              list: [
                { id: "main", default: true },
                {
                  id: "recall",
                  model: { primary: SOL, fallbacks: [] },
                  workspace: join(root, "workspace"),
                },
              ],
            }
            : {}),
          defaults: {
            model: { primary: "fixture/" + MODEL, fallbacks: [] },
            ...(sol
              ? {
                models: {
                  ["fixture/" + MODEL]: {},
                  [SOL]: { agentRuntime: { id: "codex" } },
                },
              }
              : {}),
            memorySearch: { enabled: false },
          },
        },
        plugins: {
          allow: ["openai", "moon", ...(sol ? ["codex"] : [])],
          load: { paths: [plugin] },
          slots: { contextEngine: "legacy", memory: "none" },
          entries: {
            ...(sol ? { codex: pilotCodexEntry(sol.binary) } : {}),
            moon: {
              enabled: true,
              config: {
                moonPath: shim,
                moonHome: home,
                mode: "lexical",
                learningEnabled: false,
                embeddingEnabled: false,
              },
            },
          },
        },
        tools: {
          allow: [
            "moon_write",
            "moon_search",
            "moon_private_search",
            "moon_private_read",
          ],
        },
      },
    });
    const draft = {
      displayName: "Vault rehearsal",
      visibility: "draft",
      timeoutMs: 240_000,
    } as const;
    client = await personalClient(gateway, launcher, draft);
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
    client.close();
    client = await personalClient(gateway, launcher, {
      ...draft,
      agentId: sol ? "recall" : "main",
    });
    fixture.set(QUESTION);
    if (sol) console.error("Dispatching one fresh Sol recall chat.");
    const recallInput = await client.send(QUESTION);
    assert.notEqual(recallInput.sessionKey, correctedInput.sessionKey);
    const delivered = await client.finalAnswer();
    const answer = delivered.text;
    if (delivered.model) {
      assert(
        (sol ? [SOL, SOL.split("/")[1]] : [MODEL]).includes(delivered.model),
        "Unexpected model in the delivered chat history",
      );
    }
    const privateCalls = (await Deno.readTextFile(shim + ".calls")).trim()
      .split("\n");
    assert(
      privateCalls.includes("private-search") &&
        privateCalls.lastIndexOf("private-read") >
          privateCalls.indexOf("private-search"),
      answer === "Private tools unavailable."
        ? "Private tools unavailable in personal draft"
        : "Expected private search then exact read (successful calls: " +
          privateCalls.filter(Boolean).length + ")",
    );
    if (!sol) {
      assert.deepEqual(fixture.recalled(), {
        searchedRevision: corrected.record.revision,
        openedEvidence: corrected.citation.reference,
      }, "Fresh chat must search and open the corrected private revision");
    }
    assert(
      answer.includes(currentSeal) &&
        answer.includes(corrected.citation.reference) &&
        !answer.toLowerCase().includes("bronze") &&
        !answer.includes(saved.citation.reference),
      "Delivered answer must cite the correction",
    );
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
    for (
      const [name, input] of [
        ["moon_write", {}],
        ["moon_private_search", { query: "rehearsal seal" }],
        ["moon_private_read", { reference: corrected.record.revision }],
      ] as const
    ) {
      const denied = await invoke(name, input);
      await denied.body?.cancel();
      assert(
        [403, 404].includes(denied.status),
        "Unscoped route allowed " + name,
      );
    }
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
      fresh_chat: true,
      recall_model: sol ? SOL : "scripted fixture",
      private_tool_calls: privateCalls,
      delivered_identifier: currentSeal,
      delivered_citation: corrected.citation.reference,
      memories: 1,
      revisions: 2,
      distinct_evidence_receipts: 2,
      engine_commit_replay: "duplicate for both original inputs",
      l1_jobs: 0,
      unscoped_write: "denied",
      unscoped_private_reads: "denied",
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
