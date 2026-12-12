import { hookModel, modelRunner } from "./recall-fixture.ts";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { zstdCompressSync } from "node:zlib";
import plugin, { __moonTest } from "./index.js";

async function fixtureSetting(name: string) {
  const permission = await Deno.permissions.query({
    name: "env",
    variable: name,
  });
  return permission.state === "granted" ? Deno.env.get(name) : undefined;
}

const binary = await fixtureSetting("MOON_TEST_BINARY");
const fixtureRoot = await fixtureSetting("MOON_PROFILE_TEST_ROOT");
if (
  await fixtureSetting("MOON_REQUIRE_REAL_BINARY") === "1" &&
  (!binary || !fixtureRoot)
) {
  throw new Error(
    "Profile learning integration requires an isolated fixture directory and Moon binary",
  );
}

type Handler = (
  event: Record<string, unknown>,
  ctx: Record<string, unknown>,
) => Promise<unknown>;

function committedTurn(
  sessionId: string,
  sessionKey: string,
  id: string,
  text: string,
  timestamp = 100,
) {
  const admission = {
    agentId: "main",
    sessionId,
    sessionKey,
    storePath: "fixture",
    generation: "1",
    entryId: id,
    logicalTurnId: id,
    idempotencyKey: id,
    role: "user",
    rawSeq: 1,
  };
  return {
    advancementKey: "advance-" + id,
    admission,
    terminal: { ...admission, entryId: "assistant-" + id, rawSeq: 2 },
    sessionId,
    sessionKey,
    messages: [{ role: "user", content: text, timestamp }, {
      role: "assistant",
      content: "Synthetic generated reply.",
      timestamp: timestamp + 100,
    }],
  };
}

type WebchatCase = {
  label: string;
  profile?: string;
  owner?: string;
  creator?: string;
  incognito?: boolean;
  inactive?: boolean;
  changedText?: boolean;
  timestamp?: number;
  provenance?: string;
  projection?: "absent" | "id-only" | "text-only" | "empty";
  slot?: string;
  context?: Record<string, unknown>;
};

function webchatReceipt(
  db: DatabaseSync,
  item: WebchatCase,
  sender: string,
  text: string,
) {
  const sessionId = "personal-" + item.label;
  const sessionKey = "agent:main:dashboard:" + sessionId;
  const runId = "run-" + item.label, id = runId + ":user";
  const native = JSON.stringify({
    message: {
      role: "user",
      content: item.changedText ? "Different original." : text,
      timestamp: item.timestamp ?? 100,
      provenance: { kind: item.provenance ?? "external_user" },
      __openclaw: {
        senderId: sender,
        senderIdentity: { type: "profile", id: sender },
        requesterOrigin: {
          senderId: sender,
          sessionKey,
          messageProvider: "webchat",
          chatType: "direct",
        },
        transport: {
          channel: "webchat",
          clients: [{ id: "openclaw-control-ui" }],
        },
        upstreamUserText: text,
      },
    },
  });
  db.prepare(
    "INSERT INTO session_nodes VALUES(?,?,1,?,'operator','human',?)",
  ).run(
    sessionKey,
    sessionId,
    JSON.stringify({ chatType: "direct", incognito: item.incognito }),
    item.creator ?? sender,
  );
  db.prepare(
    "INSERT INTO transcript_event_identities VALUES(?,1,?,'message')",
  ).run(sessionId, id);
  const compressed = item.label === "guest";
  db.prepare("INSERT INTO transcript_events VALUES(?,1,?,?,?,'user')").run(
    sessionId,
    compressed ? null : native,
    compressed ? zstdCompressSync(Buffer.from(native)) : null,
    Buffer.byteLength(native),
  );
  if (!item.inactive) {
    db.prepare("INSERT INTO session_transcript_active_events VALUES(?,1)")
      .run(sessionId);
  }
  const request: Record<string, unknown> = {
    prompt: "An unrelated projection of the conversation.",
  };
  if (item.projection !== "absent" && item.projection !== "id-only") {
    request.currentUserMessage = item.projection === "empty" ? "" : text;
  }
  if (item.projection !== "absent" && item.projection !== "text-only") {
    request.currentUserMessageId = id;
  }
  return {
    request,
    ctx: {
      ...hookModel,
      agentId: "main",
      sessionId,
      sessionKey,
      runId,
      channel: "webchat",
      senderId: sender,
      trigger: "user",
      inputProvenance: { kind: "external_user" },
      hookInvocation: { assertActive() {} },
      ...item.context,
    },
    key: __moonTest.admissionKey("main", sessionId, sessionKey, id),
    turn: committedTurn(sessionId, sessionKey, id, text),
  };
}

Deno.test({
  name:
    "registered profiles fence private history and exact Discord room admissions can learn with native memory disabled",
  ignore: !binary || !fixtureRoot,
  fn: async (t) => {
    const directory = await Deno.makeTempDir({ dir: fixtureRoot });
    const profile = "profile-fixture", master = "discord:123456789012345678";
    const guest = "profile-guest";
    const home = directory + "/moon", host = directory + "/openclaw";
    await Deno.mkdir(home);
    await Deno.mkdir(host + "/state", { recursive: true });
    await Deno.mkdir(host + "/agents/main/agent", { recursive: true });
    const profiles = new DatabaseSync(host + "/state/openclaw.sqlite");
    const transcript = new DatabaseSync(
      host + "/agents/main/agent/openclaw-agent.sqlite",
    );
    try {
      // The native input comes from the same active transcript and identity
      // projections the Gateway maintains. No adapter identity check is stubbed.
      profiles.exec(
        `CREATE TABLE user_profiles(id TEXT PRIMARY KEY,merged_into TEXT);
        CREATE TABLE user_profile_identities(provider TEXT,subject TEXT,profile_id TEXT);
        INSERT INTO user_profiles VALUES('profile-fixture',NULL),('profile-guest',NULL),('gateway-owner',NULL);`,
      );
      profiles.prepare(
        "INSERT INTO user_profile_identities VALUES('channel.identity',?,?)",
      ).run(
        JSON.stringify(["discord", "default", master.slice("discord:".length)]),
        profile,
      );
      transcript.exec(
        `CREATE TABLE session_nodes(session_key,current_session_id,entry_valid,entry_json);
        CREATE TABLE transcript_event_identities(session_id,seq,message_idempotency_key,event_type);
        CREATE TABLE transcript_events(session_id,seq,event_json,event_zstd,event_utf8_bytes,message_role);
        CREATE TABLE session_transcript_active_events(session_id,event_seq);`,
      );
      await Deno.writeTextFile(
        home + "/moon.toml",
        `[master]\nprofile_id = "${profile}"\nmemory_principal = "${master}"\n[learning.l1]\nenabled = false\n`,
      );
      const hooks = new Map<string, Handler>();
      let factory:
        | (() => ReturnType<typeof __moonTest.createMoonContextEngine>)
        | undefined;
      const errors: string[] = [];
      type StorageConfig = {
        agents?: { entries: Record<string, { agentDir: string }> };
        database?: {
          engine?: string;
          families?: Record<string, { engine: string }>;
        };
        session?: { store: string };
        plugins?: { slots: { memory: string } };
      };
      let current: StorageConfig = { plugins: { slots: { memory: "none" } } };
      const respond = modelRunner();
      let modelCalls = 0;
      let privateReads = 0;
      let afterConfigRead: (() => void) | undefined;
      const identityRuntime = {
        config: { current: () => current },
        agent: {
          runEmbeddedAgent(params: Record<string, unknown>) {
            modelCalls++;
            return respond(params);
          },
          resolveAgentDir: (cfg: StorageConfig, id: string) =>
            cfg.agents?.entries[id]?.agentDir ??
              join(host, "agents", id, "agent"),
        },
        state: { resolveStateDir: () => host },
      };
      const pluginConfig = {
        moonHome: home,
        moonPath: binary,
        mode: "lexical",
        embeddingEnabled: false,
        failOpen: false,
        automaticRecall: true,
      };
      const api = {
        config: {
          plugins: {
            slots: { contextEngine: "moon" },
            entries: { moon: { hooks: { allowConversationAccess: true } } },
          },
        },
        pluginConfig,
        resolvePath: (value: string) => value,
        logger: { error: (message: string) => errors.push(message) },
        runtime: {
          ...identityRuntime,
          system: {
            async runCommandWithTimeout(
              argv: string[],
              options: { input?: string },
            ) {
              assert.equal(argv[0], binary);
              assert.equal(argv[argv.indexOf("--home") + 1], home);
              if (
                argv.includes("history") ||
                (argv.includes("recall-candidates") &&
                  argv[argv.indexOf("--audience-json") + 1] !== "[]")
              ) privateReads++;
              const child = new Deno.Command(argv[0], {
                args: argv.slice(1),
                stdin: "piped",
                stdout: "piped",
                stderr: "piped",
              }).spawn();
              const writer = child.stdin.getWriter();
              await writer.write(new TextEncoder().encode(options.input ?? ""));
              await writer.close();
              const result = await child.output();
              if (
                afterConfigRead && argv.includes("config") &&
                argv.includes("show")
              ) {
                afterConfigRead();
                afterConfigRead = undefined;
              }
              return {
                code: result.code,
                stdout: new TextDecoder().decode(result.stdout),
                stderr: new TextDecoder().decode(result.stderr),
              };
            },
          },
        },
        on: (name: string, fn: Handler) => hooks.set(name, fn),
        registerContextEngine: (_name: string, fn: typeof factory) => {
          factory = fn;
        },
        registerService() {},
        registerCompactionProvider() {},
      };
      plugin.register(api);
      assert(factory);
      const engine = factory();
      const prepare = hooks.get("before_prompt_build");
      assert(prepare);
      const cases = [
        {
          client: "openclaw-tui",
          user: profile,
          text: "The synthetic terminal label is fern.",
          owner: master,
        },
        {
          client: "openclaw-control-ui",
          user: profile,
          text: "The synthetic website label is lilac.",
          owner: master,
        },
        {
          client: "openclaw-control-ui",
          user: guest,
          text: "The guest's synthetic label is coral.",
          owner: "openclaw:" + guest,
        },
        {
          client: "openclaw-tui",
          user: "gateway-owner",
          text: "The shared synthetic label is grey.",
          owner: null,
        },
      ];
      for (const [index, item] of cases.entries()) {
        const sessionId = "test-session-" + index,
          sessionKey = "agent:main:" + sessionId;
        const id = "user-entry-" + index;
        const ctx = {
          ...hookModel,
          agentId: "main",
          sessionId,
          sessionKey,
          runId: "test-run-" + index,
          trigger: "user",
          inputProvenance: { kind: "external_user" },
          memoryAudience: {
            kind: "conversation",
            agentId: "main",
            sessionId,
            sessionKey,
          },
          assertMemoryAudienceCurrent() {},
        };
        const metadata = {
          senderId: item.user,
          senderIdentity: { type: "profile", id: item.user },
          requesterOrigin: {
            sessionKey,
            messageProvider: "webchat",
            chatType: "direct",
            senderId: item.user,
          },
          transport: { clients: [{ id: item.client }] },
        };
        const native = JSON.stringify({
          message: { role: "user", content: item.text, __openclaw: metadata },
        });
        // OpenClaw stores some native sessions without chatType and some
        // user events as bounded Zstd rather than plaintext JSON.
        transcript.prepare("INSERT INTO session_nodes VALUES(?,?,1,?)").run(
          sessionKey,
          sessionId,
          index % 2 ? '{"chatType":"direct"}' : "{}",
        );
        transcript.prepare(
          "INSERT INTO transcript_event_identities VALUES(?,1,?,'message')",
        ).run(sessionId, id);
        transcript.prepare(
          "INSERT INTO transcript_events VALUES(?,1,?,?,?,'user')",
        ).run(
          sessionId,
          index % 2 ? native : null,
          index % 2 ? null : zstdCompressSync(Buffer.from(native)),
          Buffer.byteLength(native),
        );
        transcript.prepare(
          "INSERT INTO session_transcript_active_events VALUES(?,1)",
        ).run(sessionId);
        await prepare({
          currentUserMessage: item.text,
          currentUserMessageId: id,
        }, ctx);
        const key = __moonTest.admissionKey("main", sessionId, sessionKey, id);
        assert(key);
        const committed = committedTurn(sessionId, sessionKey, id, item.text);
        const database = new DatabaseSync(home + "/state/moon.sqlite", {
          readOnly: true,
        });
        try {
          const binding = database.prepare(
            "SELECT sender, owners_json, audience_json FROM privacy_admissions WHERE admission_key=?",
          ).get(key);
          if (item.owner) {
            assert.equal(
              binding?.sender,
              item.owner,
              "admitted sender for " + item.client + ": " + errors.join(" | "),
            );
            assert.deepEqual(JSON.parse(String(binding.owners_json)), [
              item.owner,
            ]);
            assert.deepEqual(JSON.parse(String(binding.audience_json)), [
              item.owner,
            ]);
          } else {
            assert.equal(binding, undefined);
          }
          assert.deepEqual(await engine.commitTurn(committed), {
            status: "committed",
          });
          assert.deepEqual(await engine.commitTurn(committed), {
            status: item.owner ? "duplicate" : "committed",
          });
          const evidence = database.prepare(
            `SELECT c.content, d.scope, speaker.sender, a.kind, a.readers_json
            FROM evidence_admissions b JOIN evidence_sessions e ON e.id=b.evidence_id
            JOIN documents d ON d.id=e.document_id JOIN chunks c ON c.document_id=d.id
            JOIN speaker_memory_scopes speaker ON speaker.scope=d.scope
            JOIN privacy_audiences a ON a.scope=speaker.audience_scope WHERE b.admission_key=?`,
          ).all(key);
          if (!item.owner) {
            assert.deepEqual(evidence, []);
            continue;
          }
          assert.equal(evidence.length, 1);
          assert.equal(evidence[0].content, "User:\n" + item.text);
          assert.equal(evidence[0].sender, item.owner);
          assert.equal(evidence[0].kind, "private");
          assert.deepEqual(JSON.parse(String(evidence[0].readers_json)), [
            item.owner,
          ]);
          const counts = database.prepare(
            "SELECT count(*) AS scopes FROM speaker_memory_scopes WHERE sender=?",
          ).get(item.owner);
          assert.equal(counts?.scopes, 1);
        } finally {
          database.close();
        }
      }
      // Replace Discord's external /users/<id> read only. The registered hook
      // still resolves profiles in host SQLite and runs every real Moon CLI command.
      const masterId = master.slice("discord:".length),
        otherId = "789456123012345678";
      const services = __moonTest.promptRecallServices;
      const verifyHuman = services.human;
      const verifyAccess = services.access;
      services.human = (
        _api: unknown,
        target: { accountId: string; senderId: string },
      ) =>
        Promise.resolve(
          target.accountId === "default" &&
            [masterId, otherId].includes(target.senderId),
        );
      const database = new DatabaseSync(home + "/state/moon.sqlite", {
        readOnly: true,
      });
      try {
        let turn = 0;
        const dm = async (senderId: string, text: string, save = false) => {
          const id = "dm-entry-" + ++turn, sessionId = "dm-session-" + senderId;
          const sessionKey = "agent:main:discord:direct:" + senderId;
          const packet = await prepare({
            currentUserMessageId: id,
            currentUserMessage: text,
          }, {
            ...hookModel,
            channel: "discord",
            accountId: "default",
            trigger: "user",
            senderId,
            chatId: senderId,
            agentId: "main",
            sessionId,
            sessionKey,
            runId: "dm-run-" + turn,
            inputProvenance: { kind: "external_user" },
            memoryAudience: { kind: "owner-private", agentId: "main" },
            assertMemoryAudienceCurrent() {},
          }) as { prependContext?: string } | undefined;
          const key = __moonTest.admissionKey(
            "main",
            sessionId,
            sessionKey,
            id,
          );
          const row = database.prepare(
            "SELECT sender FROM privacy_admissions WHERE admission_key=?",
          ).get(key);
          assert(
            row,
            "DM must succeed with a verified private grant: " +
              errors.join(" | "),
          );
          if (save) {
            const accepted = committedTurn(
              sessionId,
              sessionKey,
              id,
              text,
              100 + turn * 200,
            );
            assert.deepEqual(await engine.commitTurn(accepted), {
              status: "committed",
            });
            assert.deepEqual(await engine.commitTurn(accepted), {
              status: "duplicate",
            });
          }
          return {
            text: packet?.prependContext ?? "",
            owner: String(row.sender),
          };
        };
        const history =
            "Show the original messages across all my authorised chats",
          ordinaryText = "The other Discord user's synthetic label is apricot.";
        assert.equal(
          database.prepare(
            "SELECT principal FROM master_discord_principals WHERE principal=?",
          ).get(master)?.principal,
          master,
        );
        const linked = await dm(masterId, history);
        assert.equal(linked.owner, master);
        assert(
          linked.text.includes(cases[0].text) &&
            linked.text.includes(cases[1].text),
        );
        assert(!linked.text.includes(cases[2].text));

        // The anchor is linked to `profile`, never to `guest`. Profile changes
        // or removal must never free this raw ID to open cross-channel memory.
        for (
          const settings of [
            `[master]\nprofile_id = "${guest}"\nmemory_principal = "${master}"\n`,
            "",
          ]
        ) {
          await Deno.writeTextFile(
            home + "/moon.toml",
            settings + "[learning.l1]\nenabled = false\n",
          );
          const denied = await dm(masterId, history);
          assert.match(denied.owner, /^peer:[a-f0-9]{64}$/);
          assert(
            !denied.text.includes(cases[0].text) &&
              !denied.text.includes(cases[1].text),
          );
        }
        const ordinary = await dm(otherId, ordinaryText, true);
        assert.equal(ordinary.owner, "discord:" + otherId);
        const otherHistory = await dm(otherId, history);
        assert(otherHistory.text.includes(ordinaryText));
        assert(
          !otherHistory.text.includes(cases[0].text) &&
            !otherHistory.text.includes(cases[1].text),
        );

        // The same request can retrieve private history above. With prompt
        // recall disabled it contributes no text but still queues exactly one
        // job for a verified, accepted input, including a replay.
        pluginConfig.automaticRecall = false;
        await Deno.writeTextFile(
          home + "/moon.toml",
          "[learning.l1]\nenabled = true\n",
        );
        const callsBefore = modelCalls;
        const captured = await dm(otherId, history, true);
        assert.equal(modelCalls, callsBefore);
        assert.equal(captured.owner, "discord:" + otherId);
        assert.equal(captured.text, "");
        const intake = database.prepare(
          `SELECT j.status, d.body FROM l1_intake_jobs j
            JOIN evidence_sessions e ON e.id=j.evidence_id
            JOIN documents d ON d.id=e.document_id`,
        ).all();
        assert.deepEqual(intake.map((r) => [r.status, r.body]), [
          ["pending", "User:\n" + history],
        ]);
        // Let the production scheduler process two later turns. Only the
        // model decisions are scripted. No distill, link or search CLI call
        // is issued by the fixture.
        const facts = [
          "The ZX91 survey uses an ivory calibration marker.",
          "The ivory calibration marker needs an annual inspection.",
        ];
        const correction = "象牙校准标记现已改为每季度检查一次。";
        const original = facts[1];
        for (const fact of facts) await dm(otherId, fact, true);
        assert.equal(modelCalls, callsBefore);
        const decisions: string[] = [];
        const stages = { l1: true, l2: false, relationships: true };
        const worker = __moonTest.createLearningScheduler(
          {
            ...api,
            pluginConfig: { ...pluginConfig, primaryModel: "fixture/learning" },
            runtime: {
              ...api.runtime,
              agent: {
                ...api.runtime.agent,
                runEmbeddedAgent(
                  p: { prompt: string; sessionPersistence: string },
                ) {
                  assert.equal(p.sessionPersistence, "detached");
                  const packet =
                    p.prompt.split("Original evidence (JSON):\n")[1];
                  let output;
                  if (packet) {
                    const { left, right } = JSON.parse(packet);
                    const a = left.originals[0], b = right.originals[0];
                    assert.deepEqual(
                      new Set([a.quote, b.quote]),
                      new Set(facts),
                    );
                    decisions.push("link");
                    output = {
                      decision: "link",
                      kind: "related",
                      basis: "explicit",
                      reason: "evidence_supports",
                      direction: "left_to_right",
                      left_quote: a.quote,
                      left_reference: a.reference,
                      right_quote: b.quote,
                      right_reference: b.reference,
                    };
                  } else if (p.prompt.endsWith("User:\n" + correction)) {
                    assert(
                      p.prompt.includes("Recent memories for comparison only"),
                    );
                    const recent = JSON.parse(
                      p.prompt.split("Recent memories: ")[1].split("\n")[0],
                    );
                    const target = recent.find((m: { content: string }) =>
                      m.content === original
                    );
                    assert(
                      target && target.canonical_key === "fixture:marker-1",
                    );
                    decisions.push("correct");
                    output = {
                      eligible: true,
                      memories: [{
                        replace_id: target.document_id,
                        content: correction,
                        confidence: 0.99,
                        importance: 0.9,
                      }],
                    };
                  } else {
                    // An earlier fact may also occur among active memories.
                    const index = facts.findIndex((f) =>
                      p.prompt.endsWith("User:\n" + f)
                    );
                    assert(
                      index >= 0 || p.prompt.endsWith("User:\n" + history),
                    );
                    decisions.push(index >= 0 ? "learn" : "skip");
                    output = {
                      eligible: index >= 0,
                      memories: index < 0 ? [] : [{
                        canonical_key: "fixture:marker-" + index,
                        kind: "fact",
                        content: facts[index],
                        evidence_quote: facts[index],
                        importance: 0.9,
                        confidence: 0.99,
                        supersedes_document_id: null,
                      }],
                    };
                  }
                  return { payloads: [{ text: JSON.stringify(output) }] };
                },
              },
            },
          },
          undefined,
          stages,
        );
        await worker.tick();
        await worker.tick();
        assert.deepEqual(errors, []);
        assert.equal(
          database.prepare("SELECT count(*) AS n FROM memory_items")
            .get()?.n,
          2,
        );
        assert.deepEqual(decisions.sort(), ["learn", "learn", "link", "skip"]);
        assert.equal(
          database.prepare("SELECT count(*) AS n FROM vault_relationships")
            .get()?.n,
          1,
        );
        pluginConfig.automaticRecall = true;
        const recall = await dm(otherId, "ZX91");
        assert(facts.every((fact) => recall.text.includes(fact)));
        assert(
          recall.text.includes('"via"') && recall.text.includes('"related"'),
        );
        const isolated = await dm(masterId, "ZX91");
        assert(facts.every((fact) => !isolated.text.includes(fact)));

        // A cross-language replacement must discover the previous peer again.
        // Replaying the admitted correction must neither duplicate the head
        // nor make the old edge visible in the new recall packet.
        pluginConfig.automaticRecall = false;
        await dm(otherId, correction, true);
        facts[1] = correction;
        decisions.length = 0;
        await worker.tick();
        await worker.tick();
        assert.deepEqual(errors, []);
        assert.deepEqual(decisions, ["correct", "link"]);
        assert.equal(
          database.prepare("SELECT count(*) AS n FROM memory_heads").get()?.n,
          2,
        );
        assert.equal(
          database.prepare(
            "SELECT count(*) AS n FROM memory_items WHERE superseded_by IS NOT NULL",
          ).get()?.n,
          1,
        );
        pluginConfig.automaticRecall = true;
        const repaired = await dm(otherId, "ZX91");
        assert(facts.every((f) => repaired.text.includes(f)));
        assert(
          repaired.text.includes('"via"') && !repaired.text.includes(original),
        );
        const outsider = await dm(masterId, "ZX91");
        assert(
          !outsider.text.includes(correction) &&
            !outsider.text.includes(original),
        );
        await Deno.writeTextFile(
          home + "/moon.toml",
          "[learning.l1]\nenabled = false\n",
        );

        // OpenClaw omits its memory audience when native memory is disabled.
        // A live Discord prompt can bind only its exact active user receipt.
        const chatId = "345678901234567890";
        const messageId = "456789012345678901";
        const sessionKey = `agent:main:discord:channel:${chatId}`;
        const sessionId = "native-memory-disabled";
        const sourceId = (postId: string) =>
          "channel-user:v1:" + createHash("sha256").update(
            JSON.stringify([
              "discord",
              "default",
              `channel:${chatId}`,
              postId,
            ]),
          ).digest("hex");
        const id = sourceId(messageId);
        const text =
          "Show our chat history for the synthetic apricot workflow.";
        const native = JSON.stringify({
          message: {
            content: text,
            __openclaw: {
              senderId: otherId,
              senderIdentity: {
                type: "observation",
                id: otherId,
                senderKind: "unknown",
                pluginId: "discord",
                accountId: "default",
              },
              requesterOrigin: {
                accountId: "default",
                chatType: "channel",
                conversationId: chatId,
                messageProvider: "discord",
                senderId: otherId,
                sessionKey,
              },
              transport: { channel: "discord", messageId },
              upstreamUserText: text + "\nCurrent time: 09:30 UTC",
            },
          },
        });
        transcript.prepare("INSERT INTO session_nodes VALUES(?,?,1,?)").run(
          sessionKey,
          sessionId,
          '{"chatType":"channel"}',
        );
        transcript.prepare(
          "INSERT INTO transcript_event_identities VALUES(?,1,?,'message')",
        ).run(sessionId, id);
        transcript.prepare(
          "INSERT INTO transcript_events VALUES(?,1,NULL,?,?,'user')",
        ).run(
          sessionId,
          zstdCompressSync(Buffer.from(native)),
          Buffer.byteLength(native),
        );
        const ctx = {
          ...hookModel,
          agentId: "main",
          sessionId,
          sessionKey,
          runId: "discord-room-run",
          channel: "discord",
          accountId: "default",
          senderId: otherId,
          chatId,
          trigger: "user",
          hookInvocation: { assertActive() {} },
        };
        const owner = `discord:${otherId}`;
        const bot = "bot:discord:567890123456789012";
        const laterReader = "discord:456789012345678923";
        const originalHash = createHash("sha256").update(text).digest("hex");
        let inspections = 0;
        services.access = (_api, target) => {
          assert.equal(target.learningReceipt.messageId, messageId);
          assert.equal(target.channelId, chatId);
          assert.equal(target.senderId, otherId);
          inspections++;
          return Promise.resolve(
            target.learningReceipt.textHash === originalHash
              ? {
                readers: [owner, laterReader, bot],
                owners: [owner, laterReader],
              }
              : null,
          );
        };
        const request = { currentUserMessage: text, currentUserMessageId: id };
        const key = __moonTest.admissionKey("main", sessionId, sessionKey, id);
        const binding = () =>
          database.prepare(
            "SELECT sender,owners_json,audience_json FROM privacy_admissions WHERE admission_key=?",
          ).get(key);
        await prepare(request, ctx);
        assert.equal(
          inspections,
          0,
          "an inactive receipt fails before Discord I/O",
        );
        assert.equal(binding(), undefined);
        transcript.prepare(
          "INSERT INTO session_transcript_active_events VALUES(?,1)",
        ).run(sessionId);
        await prepare(request, {
          ...ctx,
          memoryAudience: { agentId: "other" },
        });
        await prepare(request, { ...ctx, senderId: masterId });
        assert.equal(
          inspections,
          0,
          "an invalid host grant or sender cannot fall back",
        );
        assert.equal(binding(), undefined);
        // A queued batch uses the last Discord ID with combined text. The
        // active uncompressed event must not admit any preceding message.
        const stored = JSON.parse(native);
        stored.message.content = "An earlier Discord post.\n" + text;
        transcript.prepare(
          "UPDATE transcript_events SET event_json=?,event_zstd=NULL WHERE session_id=?",
        ).run(JSON.stringify(stored), sessionId);
        await prepare(request, ctx);
        assert.equal(binding(), undefined);
        stored.message.content = [{
          type: "text",
          text,
          summary: "An extra projected passage.",
        }];
        transcript.prepare(
          "UPDATE transcript_events SET event_json=? WHERE session_id=?",
        ).run(JSON.stringify(stored), sessionId);
        await prepare(request, ctx);
        assert.equal(binding(), undefined);
        stored.message.content = [{ type: "text", text }];
        transcript.prepare(
          "UPDATE transcript_events SET event_json=? WHERE session_id=?",
        ).run(JSON.stringify(stored), sessionId);
        const host = { config: {}, runtime: identityRuntime };
        assert.equal(
          (await __moonTest.readHostAdmission(host, ctx, id, "channel"))
            ?.sourceTextHash,
          originalHash,
          "a single host text block has the same exact source as a string",
        );
        transcript.prepare(
          "UPDATE transcript_events SET event_json=NULL,event_zstd=? WHERE session_id=?",
        ).run(zstdCompressSync(Buffer.from(native)), sessionId);
        const result = await prepare(request, ctx) as
          | { prependContext?: string }
          | undefined;
        assert(!result?.prependContext?.includes(ordinaryText));
        assert(!result?.prependContext?.includes("could not verify"));
        const saved = binding();
        assert.equal(saved?.sender, owner);
        assert.deepEqual(JSON.parse(String(saved.owners_json)), [owner]);
        assert.deepEqual(
          JSON.parse(String(saved.audience_json)),
          [bot, laterReader, owner].sort(),
        );
        const turnInput = committedTurn(sessionId, sessionKey, id, text);
        assert.deepEqual(await engine.commitTurn(turnInput), {
          status: "committed",
        });
        assert.deepEqual(await engine.commitTurn(turnInput), {
          status: "duplicate",
        });
        const evidence = database.prepare(`
          SELECT d.body,p.kind FROM evidence_admissions a
          JOIN evidence_sessions e ON e.id=a.evidence_id JOIN documents d ON d.id=e.document_id
          JOIN speaker_memory_scopes s ON s.scope=d.scope
          JOIN privacy_audiences p ON p.scope=s.audience_scope WHERE a.admission_key=?
        `).all(key);
        assert.deepEqual(evidence.map((entry) => [entry.body, entry.kind]), [
          [`User:\n${text}`, "private"],
        ]);
        // Older versions recorded multiple owners under the same stable key.
        // A later sender-only prompt cannot widen or replace that binding.
        const legacyPostId = "456789012345678902",
          legacyId = sourceId(legacyPostId);
        const legacyRequest = { ...request, currentUserMessageId: legacyId };
        const legacyTurn = committedTurn(sessionId, sessionKey, legacyId, text);
        const room = {
          readers: [owner, laterReader, bot],
          owners: [owner, laterReader],
        };
        services.access = () => Promise.resolve(room);
        await prepare(legacyRequest, {
          ...ctx,
          runId: "legacy-room-run",
          memoryAudience: {
            kind: "conversation",
            agentId: "main",
            sessionKey,
            sessionId,
          },
          assertMemoryAudienceCurrent() {},
        });
        assert.deepEqual(await engine.commitTurn(legacyTurn), {
          status: "committed",
        });
        stored.message.content = text;
        stored.message.__openclaw.transport.messageId = legacyPostId;
        transcript.prepare(
          "INSERT INTO transcript_event_identities VALUES(?,2,?,'message')",
        ).run(sessionId, legacyId);
        transcript.prepare(
          "INSERT INTO transcript_events VALUES(?,2,?,NULL,0,'user')",
        ).run(sessionId, JSON.stringify(stored));
        transcript.prepare(
          "INSERT INTO session_transcript_active_events VALUES(?,2)",
        ).run(sessionId);
        await prepare(legacyRequest, { ...ctx, runId: "legacy-room-retry" });
        assert.deepEqual(await engine.commitTurn(legacyTurn), {
          status: "duplicate",
        });
        const legacyKey = __moonTest.admissionKey(
          "main",
          sessionId,
          sessionKey,
          legacyId,
        );
        const preserved = database.prepare(
          `SELECT owners_json FROM privacy_admissions
          JOIN evidence_admissions USING(admission_key) WHERE admission_key=?`,
        ).all(legacyKey);
        assert.deepEqual(
          preserved.map((r) => JSON.parse(String(r.owners_json))),
          [[laterReader, owner].sort()],
        );
        await t.step(
          "personal webchat admission without a native memory grant",
          async () => {
            transcript.exec(`
              ALTER TABLE session_nodes ADD COLUMN created_via;
              ALTER TABLE session_nodes ADD COLUMN created_actor_type;
              ALTER TABLE session_nodes ADD COLUMN created_actor_id;
            `);
            profiles.prepare("INSERT INTO user_profiles VALUES('retired',?)")
              .run(profile);
            await Deno.writeTextFile(
              home + "/moon.toml",
              `[master]\nprofile_id = "${profile}"\nmemory_principal = "${master}"\n[learning.l1]\nenabled = true\n`,
            );
            const memoryAudience = { kind: "owner-private", agentId: "main" };
            const checks: WebchatCase[] = [
              { label: "owner", owner: master },
              { label: "guest", profile: guest, owner: "openclaw:" + guest },
              // Stock chat.send can omit both current-input fields. A partial
              // or explicitly empty projection cannot stand in for that case.
              { label: "no-fields", projection: "absent", owner: master },
              { label: "no-text", projection: "id-only" },
              { label: "no-id", projection: "text-only" },
              { label: "empty", projection: "empty" },
              { label: "withdrawn", projection: "absent" },
              { label: "wrong-text", changedText: true },
              { label: "wrong-run", context: { runId: "other-run" } },
              { label: "wrong-creator", creator: guest },
              { label: "incognito", incognito: true },
              { label: "inactive", inactive: true },
              { label: "missing-time", timestamp: 0 },
              { label: "internal", provenance: "internal_system" },
              { label: "wrong-slot", slot: "memory-core" },
              { label: "no-hook", context: { hookInvocation: undefined } },
              { label: "retired", profile: "retired" },
              { label: "shared-login", profile: "gateway-owner" },
              { label: "partial-audience", context: { memoryAudience } },
              {
                label: "partial-guard",
                context: { assertMemoryAudienceCurrent() {} },
              },
              {
                label: "revoked",
                context: {
                  memoryAudience,
                  assertMemoryAudienceCurrent() {
                    throw new Error("synthetic revoked native grant");
                  },
                },
              },
            ];
            const bindings = () =>
              Number(
                database.prepare(
                  "SELECT count(*) AS n FROM privacy_admissions",
                ).get()?.n,
              );
            const before = bindings(), reads = privateReads;
            for (const item of checks) {
              current = { plugins: { slots: { memory: item.slot ?? "none" } } };
              const { request, ctx, key, turn } = webchatReceipt(
                transcript,
                item,
                item.profile ?? profile,
                history,
              );
              assert(key);
              if (item.label === "withdrawn") {
                // Withdraw the active event while Moon is resolving its
                // principal. It must recheck the receipt before binding.
                afterConfigRead = () => {
                  transcript.prepare(
                    "DELETE FROM session_transcript_active_events WHERE session_id=?",
                  ).run(ctx.sessionId);
                };
              }
              const calls = modelCalls;
              pluginConfig.automaticRecall = false;
              assert.equal(await prepare(request, ctx), undefined, item.label);
              assert.equal(afterConfigRead, undefined, item.label);
              assert.equal(modelCalls, calls, item.label);
              const row = database.prepare(
                "SELECT sender,owners_json,audience_json FROM privacy_admissions WHERE admission_key=?",
              ).get(key);
              if (!item.owner) {
                assert.equal(row, undefined, item.label);
                continue;
              }
              assert.equal(row?.sender, item.owner, item.label);
              assert.equal(row.owners_json, JSON.stringify([item.owner]));
              assert.equal(row.audience_json, row.owners_json);
              assert.deepEqual(await engine.commitTurn(turn), {
                status: "committed",
              });
              assert.deepEqual(await engine.commitTurn(turn), {
                status: "duplicate",
              });
              const queued = database.prepare(`
                SELECT d.body, j.status, j.attempts, a.kind, s.sender
                FROM evidence_admissions b JOIN evidence_sessions e ON b.evidence_id=e.id
                JOIN documents d ON d.id=e.document_id
                JOIN speaker_memory_scopes s ON s.scope=d.scope
                JOIN privacy_audiences a ON a.scope=s.audience_scope
                JOIN l1_intake_jobs j ON j.evidence_id=e.id WHERE b.admission_key=?
              `).all(key);
              assert.deepEqual(
                queued.map((q) => [
                  q.body,
                  q.status,
                  q.attempts,
                  q.kind,
                  q.sender,
                ]),
                [["User:\n" + history, "pending", 0, "private", item.owner]],
              );
              // The same history request can retrieve private messages in a
              // verified Discord DM. A personal webchat receipt only admits input.
              pluginConfig.automaticRecall = true;
              const packet = await prepare(request, ctx) as {
                prependContext?: string;
              } | undefined;
              assert(
                !cases.some((c) => packet?.prependContext?.includes(c.text)),
              );
              assert.equal(privateReads, reads);
            }
            assert.equal(bindings(), before + 3);
          },
        );
        await t.step(
          "a fresh worker cannot spend the same intake allowance twice",
          async () => {
            // Use the three queued WebChat questions above. Pick a fixture
            // zone away from midnight so all ticks share a real civil day.
            const zone = new Date().getUTCHours() >= 22
              ? "Australia/Sydney"
              : "UTC";
            const setLimit = (limit: number) =>
              Deno.writeTextFile(
                home + "/moon.toml",
                `[master]
profile_id = "${profile}"
memory_principal = "${master}"
[learning.daily_calls]
intake = ${limit}
links = 0
knowledge = 0
review = 0
[learning.l1]
model = "fixture/primary"
fallback_model = "fixture/backup"
[learning.l2]
timezone = "${zone}"
`,
              );
            const models: string[] = [], failures: string[] = [];
            const start = () =>
              __moonTest.createLearningScheduler(
                {
                  ...api,
                  logger: { error: (line: string) => failures.push(line) },
                  runtime: {
                    ...api.runtime,
                    agent: {
                      ...api.runtime.agent,
                      runEmbeddedAgent(p: { model: string; prompt: string }) {
                        assert(p.prompt.endsWith("User:\n" + history));
                        models.push(p.model);
                        const text = p.model === "primary"
                          ? "malformed"
                          : '{"eligible":false,"memories":[]}';
                        return { payloads: [{ text }] };
                      },
                    },
                  },
                },
                undefined,
                { l1: true, l2: false },
              );
            const pending = () =>
              database.prepare(
                "SELECT attempts FROM l1_intake_jobs WHERE status='pending' ORDER BY evidence_id",
              ).all().map((r) => r.attempts);
            const usage = () =>
              database.prepare(
                "SELECT calls,fallbacks FROM learning_daily_calls WHERE kind='intake'",
              ).all().map((r) => [r.calls, r.fallbacks]);
            assert.deepEqual(pending(), [0, 0, 0]);
            await setLimit(2);
            for (let boot = 0; boot < 2; boot++) {
              const worker = start();
              await worker.tick();
              await worker.stop();
              assert.deepEqual(failures, []);
              assert.deepEqual(models, ["primary", "backup"]);
              assert.deepEqual(usage(), [[2, 1]]);
              assert.deepEqual(pending(), [0, 0]);
            }
            // Exactly one new slot covers the next primary. Its invalid
            // response cannot start a backup, and the failed job survives.
            await setLimit(3);
            const worker = start();
            await worker.tick();
            await worker.stop();
            assert.deepEqual(models, ["primary", "backup", "primary"]);
            assert.deepEqual(usage(), [[3, 1]]);
            assert.deepEqual(pending(), [1, 0]);
            assert.equal(failures.length, 1);
            assert.match(failures[0], /phase=model code=backend_error/);
          },
        );
      } finally {
        services.human = verifyHuman;
        services.access = verifyAccess;
        database.close();
      }
      assert.deepEqual(errors, []);
      // Old rows remain available on disk after a move. Changing the live
      // configuration must invalidate a retried admission and stale state links.
      const storageProbe = { config: {}, runtime: identityRuntime };
      const admission = () =>
        __moonTest.readHostAdmission(storageProbe, {
          agentId: "main",
          sessionId: "test-session-0",
          sessionKey: "agent:main:test-session-0",
        }, "user-entry-0");
      const links = () =>
        __moonTest.readMasterChannelSenders(
          storageProbe,
          { profile_id: profile },
          "discord",
          "default",
        );
      assert.equal((await admission())?.sender, profile);
      assert.deepEqual([...await links()], [master.slice("discord:".length)]);
      current = {
        agents: { entries: { main: { agentDir: directory + "/moved" } } },
      };
      assert.equal(await admission(), null);
      current = { session: { store: directory + "/moved/sessions.json" } };
      assert.equal(await admission(), null);
      current = { database: { families: { agent: { engine: "postgres" } } } };
      assert.equal(await admission(), null);
      assert.equal((await links()).size, 1);
      current = { database: { engine: "postgres" } };
      assert.equal(await admission(), null);
      assert.equal((await links()).size, 0);
    } finally {
      transcript.close();
      profiles.close();
      await Deno.remove(directory, { recursive: true });
    }
  },
});
