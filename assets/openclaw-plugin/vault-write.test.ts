import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { zstdCompressSync } from "node:zlib";
import { join } from "node:path";
import moon from "./index.js";

type Context = Record<string, unknown>;
type Tool = {
  execute(id: string, args: unknown, signal?: AbortSignal): Promise<{
    details: {
      record: { reference: string; revision: string };
      citation: { reference: string };
    };
  }>;
};
const sessionId = "session-fixture",
  sessionKey = "agent:main:dashboard:fixture",
  profile = "fixture-owner";
const context = {
  runId: "run-fixture",
  agentId: "main",
  sessionId,
  sessionKey,
  requesterProfile: { id: profile },
  messageChannel: "webchat",
  assertInvocationCurrent() {},
};
function fixture(
  runtime: object,
  home: string,
  binary: string,
  toolName = "moon_write",
) {
  let create!: (ctx: Context) => Tool | null;
  moon.register({
    config: { plugins: { slots: { contextEngine: "legacy" } } },
    pluginConfig: { moonHome: home, moonPath: binary },
    runtime,
    registerTool(factory: { create: typeof create }, opts: { name: string }) {
      if (opts.name === toolName) create = factory.create;
    },
    registerContextEngine() {},
    registerCompactionProvider() {},
  });
  return create;
}

Deno.test("write policy requires a current, direct, personally attributed agent turn", async () => {
  const create = fixture({}, "/fixture", "/fixture/moon");
  assert(create(context));
  for (
    const overrides of [
      { requesterProfile: undefined, messageChannel: undefined },
      { requesterProfile: undefined, sessionKey: "agent:main:http:unscoped" },
      { requesterProfile: { id: "gateway-owner" } },
      { assertInvocationCurrent: undefined },
      { runId: undefined },
      { agentId: "" },
      { sessionId: "" },
      { requesterSenderId: "different" },
      { messageChannel: "discord" },
      { backgroundRun: {} },
      { memoryFlush: { flushId: "flush" } },
      { inputProvenance: { kind: "internal_system" } },
      { memoryAudience: { kind: "conversation" } },
    ]
  ) assert.equal(create({ ...context, ...overrides }), null);
  await assert.rejects(
    create(context)!.execute("a", { text: "remember this", owners: [profile] }),
    /no arguments/,
  );
  await assert.rejects(
    create({
      ...context,
      assertInvocationCurrent() {
        throw Error("private");
      },
    })!.execute("b", {}),
    /could not verify or commit/,
  );
});

async function env(name: string) {
  return (await Deno.permissions.query({ name: "env", variable: name }))
      .state === "granted"
    ? Deno.env.get(name)
    : undefined;
}
const binary = await env("MOON_TEST_BINARY"),
  root = await env("MOON_PROFILE_TEST_ROOT");
Deno.test({
  name:
    "explicit write reopens the exact admitted request, corrects and replays against the real vault",
  ignore: !binary || !root,
  async fn() {
    const dir = await Deno.makeTempDir({ dir: root }),
      home = join(dir, "moon"),
      host = join(dir, "openclaw");
    const agent = join(host, "agents", "main", "agent"),
      state = join(host, "state");
    await Deno.mkdir(agent, { recursive: true });
    await Deno.mkdir(state);
    await Deno.mkdir(home);
    const people = new DatabaseSync(join(state, "openclaw.sqlite")),
      db = new DatabaseSync(join(agent, "openclaw-agent.sqlite"));
    const cfg = {
      gateway: {
        auth: {
          mode: "trusted-proxy",
          trustedProxy: { allowUsers: ["owner@example.invalid"] },
        },
      },
    };
    let afterSearch: (() => void) | undefined;
    let vaultCommands = 0;
    async function run(argv: string[], opt: { input?: string } = {}) {
      assert.equal(argv[0], binary);
      assert.equal(argv[argv.indexOf("--home") + 1], home);
      if (argv.includes("write")) vaultCommands++;
      const child = new Deno.Command(binary!, {
        args: argv.slice(1),
        stdin: "piped",
        stdout: "piped",
        stderr: "piped",
      }).spawn();
      const writer = child.stdin.getWriter();
      await writer.write(new TextEncoder().encode(opt.input ?? ""));
      await writer.close();
      const out = await child.output();
      if (argv.includes("private-search")) afterSearch?.();
      return {
        code: out.code,
        stdout: new TextDecoder().decode(out.stdout),
        stderr: "",
      };
    }
    const register = (toolName = "moon_write") =>
      fixture(
        {
          config: { current: () => cfg },
          state: { resolveStateDir: () => host },
          agent: { resolveAgentDir: () => agent },
          system: { runCommandWithTimeout: run },
        },
        home,
        binary!,
        toolName,
      );
    try {
      people.exec(
        "CREATE TABLE user_profiles(id TEXT PRIMARY KEY,merged_into TEXT); CREATE TABLE user_profile_identities(provider TEXT, subject TEXT, profile_id TEXT); CREATE TABLE user_profile_emails(email TEXT, profile_id TEXT);",
      );
      people.prepare("INSERT INTO user_profiles VALUES(?,NULL)").run(profile);
      people.prepare("INSERT INTO user_profile_emails VALUES(?,?)").run(
        "owner@example.invalid",
        profile,
      );
      db.exec(
        `CREATE TABLE session_nodes(session_key,current_session_id,entry_valid,entry_json,created_via,created_actor_type,created_actor_id,owner_actor_type,owner_actor_id,project_id,parent_session_key,spawned_by,fork_source_session_key);
      CREATE TABLE transcript_event_identities(session_id,seq,message_idempotency_key,event_type);
      CREATE TABLE transcript_events(session_id,seq,event_json,event_zstd,event_utf8_bytes,message_role);
      CREATE TABLE session_transcript_active_events(session_id,event_seq);
`,
      );
      db.prepare(
        "INSERT INTO session_nodes(session_key,current_session_id,entry_valid,entry_json,created_via,created_actor_type,created_actor_id) VALUES(?,?,1,'{}','operator','human',?)",
      ).run(
        sessionKey,
        sessionId,
        profile,
      );
      const add = (
        seq: number,
        body: string,
        sender = profile,
        projected?: string,
        origin = "external_user",
      ) => {
        const runId = "run-" + seq, key = runId + ":user";
        const message = JSON.stringify({
          message: {
            role: "user",
            provenance: { kind: origin },
            timestamp: 1730000000000 + seq,
            content: body,
            __openclaw: {
              senderIdentity: { type: "profile", id: sender },
              senderId: sender,
              requesterOrigin: {
                messageProvider: "webchat",
                senderId: sender,
                sessionKey,
                chatType: "direct",
              },
              transport: {
                channel: "webchat",
                clients: [{ id: "openclaw-control-ui" }],
              },
              upstreamUserText: projected,
            },
          },
        });
        db.prepare(
          "INSERT INTO transcript_event_identities VALUES(?,?,?,'message')",
        ).run(sessionId, seq, key);
        const compressed = seq % 2 === 0;
        db.prepare("INSERT INTO transcript_events VALUES(?,?,?,?,?,'user')")
          .run(
            sessionId,
            seq,
            compressed ? null : message,
            compressed ? zstdCompressSync(Buffer.from(message)) : null,
            Buffer.byteLength(message),
          );
        db.prepare("INSERT INTO session_transcript_active_events VALUES(?,?)")
          .run(sessionId, seq);
        return { ...context, runId };
      };
      const first = add(1, "Remember: The survey marker is brass.");
      const initial = await register()(first)!.execute("first", {});
      assert.match(
        initial.details.record.reference,
        /^moon:memory:[a-f0-9]{32}$/,
      );
      assert.match(initial.details.record.revision, /^moon:rev:[a-f0-9]{32}$/);
      assert.match(
        initial.details.citation.reference,
        /^moon:evidence:[a-f0-9]{32}$/,
      );
      assert(!JSON.stringify(initial).includes("brass"));
      assert.deepEqual(
        (await register()(first)!.execute("retry-after-restart", {})).details,
        initial.details,
      );
      const second = add(
        2,
        `Correct ${initial.details.record.revision}: The survey marker is copper.`,
      );
      const correction = await register()(second)!.execute("correct", {});
      assert.equal(
        correction.details.record.reference,
        initial.details.record.reference,
      );
      assert.notEqual(
        correction.details.record.revision,
        initial.details.record.revision,
      );
      assert.deepEqual(
        (await register()(second)!.execute("correct-retry", {})).details,
        correction.details,
      );
      assert.deepEqual(
        (await register()({ ...second, requesterProfile: undefined })!.execute(
          "resumed",
          {},
        )).details,
        correction.details,
      );
      const asking = {
        ...add(7, "What was the survey marker?"),
        deliveryContext: { channel: "webchat", to: sessionKey },
      };
      const search = () =>
        register("moon_private_search")(asking)!.execute("search", {
          query: "survey marker",
        });
      const read = (reference: string) =>
        register("moon_private_read")(asking)!.execute("read", { reference });
      const setEntry = (entry: object) =>
        db.prepare("UPDATE session_nodes SET entry_json=?").run(
          JSON.stringify(entry),
        );
      for (
        const entry of [
          {},
          { visibility: "shared" },
          { visibility: "read-only" },
          { visibility: "draft", publicShare: {} },
          { visibility: "draft", lastChannel: "discord" },
          { visibility: "draft", deliveryContext: { to: "elsewhere" } },
          { visibility: "draft", incognito: true },
        ]
      ) {
        setEntry(entry);
        await assert.rejects(search, /private vault lookup failed/);
      }
      setEntry({ visibility: "draft" });
      const found = (await search()).details as unknown as {
        records: { reference: string }[];
      };
      assert.deepEqual(found.records.map((r) => r.reference), [
        correction.details.record.revision,
      ]);
      assert.equal(
        (await read(initial.details.record.revision)).details.record,
        null,
      );
      const current = (await read(correction.details.record.revision)).details;
      assert.deepEqual(Object.keys(current), ["record"]);
      assert.equal(
        (current.record as unknown as { citation: { reference: string } })
          .citation.reference,
        correction.details.citation.reference,
      );
      for (
        const overrides of [
          { deliveryContext: { channel: "discord" } },
          { deliveryContext: { channel: "webchat", to: "another-session" } },
          { requesterProfile: { id: "gateway-owner" } },
          { backgroundRun: {} },
          { messageChannel: "discord" },
          { nativeChannelId: "foreign" },
        ]
      ) {
        assert.equal(
          register("moon_private_search")({ ...asking, ...overrides }),
          null,
        );
      }
      await assert.rejects(
        register("moon_private_search")(asking)!.execute("bad", {
          query: "survey",
          reader: "other",
        }),
      );
      for (
        const changed of [
          { visibility: "shared" },
          { visibility: "draft", deliveryContext: { accountId: "other" } },
          { visibility: "draft", deliveryContext: { threadId: "other" } },
        ]
      ) {
        afterSearch = () => setEntry(changed);
        await assert.rejects(search, /private vault lookup failed/);
        afterSearch = undefined;
        setEntry({ visibility: "draft" });
      }
      cfg.gateway.auth.trustedProxy.allowUsers = ["different@example.invalid"];
      await assert.rejects(search, /private vault lookup failed/);
      cfg.gateway.auth.trustedProxy.allowUsers = [
        "owner@example.invalid",
        "another@example.invalid",
      ];
      assert.equal(register("moon_private_search")(asking), null);
      cfg.gateway.auth.trustedProxy.allowUsers = ["owner@example.invalid"];
      people.prepare("INSERT INTO user_profiles VALUES('second-person',NULL)")
        .run();
      await assert.rejects(search, /private vault lookup failed/);
      people.prepare("DELETE FROM user_profiles WHERE id='second-person'")
        .run();
      db.prepare("UPDATE session_nodes SET created_actor_id='other'").run();
      await assert.rejects(
        register()({ ...second, requesterProfile: undefined })!.execute(
          "alien",
          {},
        ),
      );
      const previous = vaultCommands;
      for (
        const refused of [
          add(3, "Weather today?", profile, "Remember: This was projected."),
          add(4, "Remember: Another person's wording.", "some-other-person"),
          add(
            6,
            "Remember: This came from a background input.",
            profile,
            undefined,
            "internal_system",
          ),
          { ...first, runId: "uncorrelated" },
          { ...first, sessionId: "retired-session" },
        ]
      ) {
        await assert.rejects(
          register()(refused)!.execute("x", {}),
          /could not verify or commit/,
        );
      }
      const revoked = add(5, "Remember: Do not store after withdrawal.");
      await assert.rejects(register()({
        ...revoked,
        assertInputCommitAllowed() {
          throw Error("rejected");
        },
      })!.execute("x", {}));
      db.prepare(
        "DELETE FROM session_transcript_active_events WHERE event_seq=5",
      ).run();
      await assert.rejects(register()(revoked)!.execute("x", {}));
      assert.equal(vaultCommands, previous);
      people.prepare(
        "UPDATE user_profiles SET merged_into='retired' WHERE id=?",
      ).run(profile);
      await assert.rejects(register()(first)!.execute("x", {}));
    } finally {
      db.close();
      people.close();
      await Deno.remove(dir, { recursive: true });
    }
  },
});
