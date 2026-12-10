// Offline host-SDK experiment. Run with Node from the tested OpenClaw install.
// Usage: node tools/vault-capture-probe.mjs /path/to/active/openclaw
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { discordRoomAccess } from "../assets/openclaw-plugin/index.js";

const guild = "10000000000000001";
const room = "10000000000000002";
const author = "10000000000000003";
const reader = "10000000000000004";
const bot = "10000000000000005";
const reply = "The fixture has been counted.";

// The room acquires a reader during downtime. These are current Discord API
// responses supplied by the fixture. They are deliberately absent from SQLite.
async function roomAudience(members) {
  const routes = {
    [`/channels/${room}`]: {
      id: room,
      type: 0,
      guild_id: guild,
      permission_overwrites: [],
    },
    [`/guilds/${guild}`]: {
      id: guild,
      owner_id: author,
      features: [],
      roles: [{ id: guild, permissions: "66560" }],
    },
    "/users/@me": { id: bot, bot: true },
    [`/guilds/${guild}/members?limit=1000&after=0`]: [...members, bot].map((
      id,
    ) => ({ user: { id, bot: id === bot }, roles: [] })),
  };
  return await discordRoomAccess((route) => routes[route], room, author);
}

// Each phase runs in a separate Node process with an empty, explicit home.
export async function exercise(packageRoot, phase) {
  const require = createRequire(join(packageRoot, "package.json"));
  const sdk = (name) =>
    import(pathToFileURL(require.resolve(`openclaw/plugin-sdk/${name}`)).href);
  const {
    readSessionTranscriptVisibleMessageDelta: delta,
    readSessionTranscriptReplayGroups,
  } = await sdk("context-engine-transcript-runtime");
  const agentId = "vault-fixture";
  const sessionId = "a66ed384-10a2-4cef-926e-59b42230cb29";
  const sessionKey = `agent:${agentId}:discord:channel:${room}`;
  const target = {
    agentId,
    sessionId,
    sessionKey,
    storePath: resolve("state", "agents", agentId, "sessions", "sessions.json"),
  };
  const databasePath = resolve(
    "state",
    "agents",
    agentId,
    "agent",
    "openclaw-agent.sqlite",
  );

  if (phase === "interrupt") {
    const { upsertSessionEntry } = await sdk("session-store-runtime");
    const {
      appendSessionTranscriptMessageByIdentity: append,
      appendAssistantMirrorMessageByIdentity: mirror,
    } = await sdk("session-transcript-runtime");
    const {
      createLivePreviewLifecycle,
      createMessageReceiptFromOutboundResults,
    } = await sdk("channel-outbound");
    await upsertSessionEntry({
      ...target,
      entry: { sessionId, updatedAt: 1, chatType: "channel" },
    });
    await append({
      ...target,
      message: { role: "user", content: "Fixture begins.", timestamp: 1 },
    });
    const start = await delta(target);
    assert.equal(start.kind, "page");
    assert.equal(start.entries.length, 1);
    writeFileSync("prior.cursor", start.cursor);
    const originalAudience = await roomAudience([author]);
    assert.deepEqual(originalAudience?.readers, [`discord:${author}`]);

    const inputIds = [];
    for (const outcome of ["mirrored", "failed", "missing-mirror"]) {
      const input = {
        ...target,
        runId: outcome,
        idempotencyLookup: "scan",
        message: {
          role: "user",
          content: "Count the fixture.",
          timestamp: 2,
          idempotencyKey: `input-${outcome}`,
          __openclaw: {
            senderId: author,
            transport: { messageId: `source-${outcome}` },
          },
        },
      };
      const created = await append(input);
      const duplicate = await append(input);
      assert.equal(created?.appended, true);
      assert.equal(
        realpathSync(created.anchor.storePath),
        realpathSync(databasePath),
      );
      assert.equal(duplicate?.appended, false);
      assert.equal(duplicate.messageId, created.messageId);
      inputIds.push(created.messageId);
      await append({
        ...target,
        runId: outcome,
        message: {
          role: "assistant",
          content: [{ type: "text", text: reply }],
          timestamp: 3,
          api: "openai-completions",
          provider: "fixture",
          model: "fixture",
          stopReason: "stop",
          idempotencyKey: `answer-${outcome}`,
        },
      });
      // Exercise host final-delivery state with an entirely in-process transport.
      const lifecycle = createLivePreviewLifecycle();
      const deliver = () =>
        lifecycle.deliver({
          kind: "final",
          payload: { text: reply },
          deliverNormally: () => {
            if (outcome === "failed") {
              throw new Error("Fixture delivery refused");
            }
            const receipt = createMessageReceiptFromOutboundResults({
              results: [{ messageId: `platform-${outcome}` }],
            });
            return Promise.resolve({ visibleReplySent: true, receipt });
          },
        });
      if (outcome === "failed") {
        await assert.rejects(deliver, /Fixture delivery refused/);
        assert.equal(lifecycle.finalFailed, true);
        continue;
      }
      await deliver();
      assert.equal(lifecycle.finalSucceeded, true);
      // Some dispatch paths omit the mirror or fail to append after settlement.
      if (outcome === "missing-mirror") continue;
      const receipt = {
        ...target,
        expectedSessionId: sessionId,
        sourceRunId: outcome,
        text: reply,
        idempotencyKey: `mirror-${outcome}`,
        deliveryMirror: {
          kind: "channel-final",
          sourceMessageId: `source-${outcome}`,
        },
      };
      const settled = await mirror(receipt);
      assert.equal(settled.ok, true);
      assert.equal((await mirror(receipt)).messageId, settled.messageId);
    }
    // The writer's oracle is for comparison only. The recovering reader gets
    // its entries from the host cursor, with no event callback or Moon receipt.
    writeFileSync("writer-ids.json", JSON.stringify(inputIds));
    process.kill(process.pid, "SIGKILL");
    return;
  }

  assert.equal(phase, "recover");
  const cursor = readFileSync("prior.cursor", "utf8");
  const inputIds = JSON.parse(readFileSync("writer-ids.json", "utf8"));
  const page = await delta({ ...target, cursor });
  assert.equal(page.kind, "page");
  assert.equal(page.hasMore, false);
  const inputs = page.entries.filter((entry) => entry.role === "user");
  assert.deepEqual(inputs.map((entry) => entry.entryId), inputIds);
  // Verify the physical source independently of the SDK page or a filename.
  const { DatabaseSync } = await import("node:sqlite");
  const db = new DatabaseSync(databasePath, { readOnly: true });
  try {
    const row = db.prepare(
      "SELECT count(*) AS users FROM transcript_events WHERE session_id=? AND message_role='user'",
    ).get(sessionId);
    assert.equal(row.users, inputs.length + 1); // includes the initial cursor anchor
  } finally {
    db.close();
  }
  assert.deepEqual(inputs.map((entry) => entry.idempotencyKey), [
    "input-mirrored",
    "input-failed",
    "input-missing-mirror",
  ]);
  assert.ok(
    inputs.every((entry) => entry.message.__openclaw.senderId === author),
  );
  const replay = await readSessionTranscriptReplayGroups({
    ...target,
    entryIds: inputs.map((entry) => entry.entryId),
    maxBytes: 100_000,
  });
  assert.deepEqual(replay.map((group) => group.entryId), inputIds);
  assert.ok(
    replay.every((group) => group.message.__openclaw.senderId === author),
  );
  const answers = page.entries.filter((entry) =>
    entry.idempotencyKey?.startsWith("answer-")
  );
  assert.deepEqual(answers.map((entry) => entry.idempotencyKey), [
    "answer-mirrored",
    "answer-failed",
    "answer-missing-mirror",
  ]);
  const mirrors = page.entries.filter((entry) =>
    entry.message.openclawDeliveryMirror
  );
  assert.equal(mirrors.length, 1);
  assert.deepEqual(mirrors[0].message.openclawDeliveryMirror, {
    kind: "channel-final",
    sourceMessageId: "source-mirrored",
  });
  const recovered = JSON.stringify([page.entries, replay]);
  for (const id of ["platform-mirrored", "platform-missing-mirror"]) {
    assert.ok(
      !recovered.includes(id),
      "Recovered an outbound platform receipt",
    );
  }
  assert.equal(
    page.entries.length,
    inputs.length + answers.length + mirrors.length,
  );
  const again = await delta({ ...target, cursor });
  assert.equal(again.kind, "page");
  assert.deepEqual(
    again.entries.map((e) => e.entryId),
    page.entries.map((e) => e.entryId),
  );
  const next = await delta({ ...target, cursor: page.cursor });
  assert.equal(next.kind, "page");
  assert.equal(next.entries.length, 0);
  const currentAudience = await roomAudience([author, reader]);
  assert.deepEqual(currentAudience?.readers, [
    `discord:${author}`,
    `discord:${reader}`,
  ]);
  writeFileSync(
    "result.json",
    JSON.stringify({
      recovered_user_entries: inputs.length,
      recovered_authored_replies: answers.length,
      recovered_channel_final_mirrors: mirrors.length,
      duplicate_appends_and_cursor_replay: "stable_ids",
      completed_turn_acceptance: "not_established_by_a_transcript_append",
      successful_send_without_mirror_and_failed_send:
        "both_lack_settlement_evidence_in_transcript",
      original_room_readers:
        "not_recoverable_from_fixture_transcript_or_current_membership",
      private_automatic_capture: "unproven",
    }),
  );
}

if (import.meta.main) {
  assert.equal(
    process.argv.length,
    3,
    "Usage: node tools/vault-capture-probe.mjs /path/to/active/openclaw",
  );
  const packageRoot = realpathSync(process.argv[2]);
  const build = JSON.parse(
    readFileSync(join(packageRoot, "dist", "build-info.json"), "utf8"),
  );
  const root = mkdtempSync(join(tmpdir(), "moon-vault-capture-"));
  try {
    for (const dir of ["home", "state", "tmp"]) {
      mkdirSync(join(root, dir), { mode: 0o700 });
    }
    const config = join(root, "state", "openclaw.json");
    writeFileSync(
      config,
      JSON.stringify({
        plugins: { enabled: false, slots: { contextEngine: "legacy" } },
      }),
    );
    for (const phase of ["interrupt", "recover"]) {
      const child = spawnSync(process.execPath, [
        "--input-type=module",
        "--eval",
        "await (await import(process.argv[1])).exercise(process.argv[2], process.argv[3])",
        import.meta.url,
        packageRoot,
        phase,
      ], {
        cwd: root,
        timeout: 30_000,
        encoding: "utf8",
        env: {
          HOME: join(root, "home"),
          OPENCLAW_STATE_DIR: join(root, "state"),
          OPENCLAW_CONFIG_PATH: config,
          TMPDIR: join(root, "tmp"),
          PATH: dirname(process.execPath),
          NODE_DISABLE_COMPILE_CACHE: "1",
        },
      });
      if (child.error) throw child.error;
      if (
        (phase === "interrupt" && child.signal !== "SIGKILL") ||
        (phase === "recover" && child.status !== 0)
      ) {
        throw new Error(
          `Capture probe ${phase} failed (exit=${child.status}, signal=${child.signal}).`,
        );
      }
    }
    console.log(
      JSON.stringify(
        {
          openclaw_version: build.version,
          openclaw_commit: build.commit,
          storage: "real_host_sqlite",
          transport: "synthetic",
          ...JSON.parse(readFileSync(join(root, "result.json"), "utf8")),
        },
        null,
        2,
      ),
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}
