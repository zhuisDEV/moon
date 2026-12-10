import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import moon, { __moonTest } from "./index.js";

const env = "MOON_PROFILE_TEST_ROOT";
const binary =
  (await Deno.permissions.query({ name: "env", variable: "MOON_TEST_BINARY" }))
      .state === "granted"
    ? Deno.env.get("MOON_TEST_BINARY")
    : undefined;
const root =
  (await Deno.permissions.query({ name: "env", variable: env })).state ===
      "granted"
    ? Deno.env.get(env)
    : undefined;

Deno.test({
  name:
    "the vault-only service recovers admitted learning after provider failure and a lost apply receipt",
  ignore: !binary || !root,
  fn: async () => {
    assert(binary && root);
    const home = root + "/l1-recovery-" + crypto.randomUUID(),
      path = home + "/state/moon.sqlite";
    const prefix = [
      binary,
      "--home",
      home,
      "--database",
      path,
      "--dimensions",
      "64",
      "--json",
    ];
    const execute = async (argv: string[], options: { input?: string }) => {
      assert.equal(argv[0], binary);
      const child = new Deno.Command(binary, {
        args: argv.slice(1),
        stdin: "piped",
        stdout: "piped",
        stderr: "piped",
      }).spawn();
      const writer = child.stdin.getWriter();
      if (options.input) {
        await writer.write(new TextEncoder().encode(options.input));
      }
      await writer.close();
      const result = await child.output();
      return {
        code: result.code,
        stdout: new TextDecoder().decode(result.stdout),
        stderr: new TextDecoder().decode(result.stderr),
      };
    };
    const cli = async (args: string[], input?: string) => {
      const r = await execute([...prefix, ...args], { input });
      assert.equal(r.code, 0, r.stderr);
      return JSON.parse(r.stdout);
    };
    await cli(["init"]);
    const principal = "openclaw:fixture-owner", key = "f".repeat(64);
    const words = "The inspection marker for the observatory is ochre.";
    await cli([
      "privacy",
      "bind-room",
      "--admission-key",
      key,
      "--audience-json",
      JSON.stringify([principal]),
      "--owners-json",
      JSON.stringify([principal]),
      "--sender",
      principal,
    ]);
    const record = [
      "record",
      "--queue-l1",
      "--admission-key",
      key,
      "--completed-at-ms",
      "100",
      "--session-id",
      "vault-worker-recovery",
    ];
    assert.equal((await cli(record, "User:\n" + words)).changed, true);
    assert.equal((await cli(record, "User:\n" + words)).changed, false);
    const db = new DatabaseSync(path);
    let calls = 0;
    const runService = async (
      mode: "provider-fails" | "lose-receipt" | "idle" | "recover-embeddings",
    ) => {
      const errors: string[] = [];
      let service: { start(): void; stop(): Promise<void> } | undefined;
      let done!: () => void;
      const finished = new Promise<void>((r) => {
        done = r;
      });
      moon.register({
        pluginConfig: {
          moonPath: binary,
          moonHome: home,
          dimensions: 64,
          learningEnabled: true,
          embeddingEnabled: mode === "recover-embeddings",
          primaryModel: "fixture/worker",
        },
        config: { plugins: { slots: { contextEngine: "legacy" } } },
        logger: {
          error: (m: string) => {
            errors.push(m);
            done();
          },
        },
        registerContextEngine() {},
        registerCompactionProvider() {},
        registerService(s: typeof service) {
          service = s;
        },
        on() {
          assert.fail("A vault worker cannot install conversation hooks");
        },
        runtime: {
          system: {
            async runCommandWithTimeout(argv: string[], o: { input?: string }) {
              const r = await execute(argv, o);
              if (mode === "recover-embeddings" && argv.includes("config")) {
                done();
              }
              if (
                argv.includes("l1-apply") && mode === "lose-receipt" &&
                r.code === 0
              ) throw new Error("fixture lost acknowledgment");
              if (
                argv.includes("l1-prepare") &&
                JSON.parse(r.stdout).status === "idle"
              ) done();
              return r;
            },
          },
          agent: {
            runEmbeddedAgent(
              params: { prompt: string; sessionPersistence: string },
            ) {
              calls++;
              assert.equal(params.sessionPersistence, "detached");
              assert(params.prompt.includes(words));
              assert(params.prompt.includes(principal));
              if (mode === "provider-fails") {
                throw new Error("fixture confidential provider body");
              }
              assert.equal(mode, "lose-receipt");
              return {
                payloads: [{
                  text: JSON.stringify({
                    eligible: true,
                    memories: [{
                      canonical_key: "fixture:observatory",
                      kind: "fact",
                      content: words,
                      evidence_quote: words,
                      importance: 0.9,
                      confidence: 0.99,
                      supersedes_document_id: null,
                    }],
                  }),
                }],
              };
            },
          },
        },
      });
      assert(service);
      service.start();
      let timer: ReturnType<typeof setTimeout> | undefined;
      try {
        await Promise.race([
          finished,
          new Promise((_, reject) => {
            timer = setTimeout(
              () => reject(new Error("worker did not finish")),
              10000,
            );
          }),
        ]);
      } finally {
        clearTimeout(timer);
        await service.stop();
      }
      assert.equal(
        errors.length,
        mode === "idle" || mode === "recover-embeddings" ? 0 : 1,
      );
      assert(!errors.join("").includes("confidential"));
    };
    try {
      await runService("provider-fails");
      assert.equal(
        (await cli(["learning", "status"])).l1_jobs.retry_pending,
        1,
      );
      // Advance only this fixture's retry deadline. Production uses the persisted backoff.
      db.prepare(
        "UPDATE l1_intake_jobs SET available_at_ms=1 WHERE status='pending'",
      ).run();
      await runService("lose-receipt");
      await runService("idle");
      const status = await cli(["learning", "status"]);
      assert.equal(status.l1_jobs.committed, 1);
      assert.equal(
        db.prepare("SELECT count(*) AS n FROM evidence_sessions").get()!.n,
        1,
      );
      assert.equal(
        db.prepare("SELECT count(*) AS n FROM memory_items").get()!.n,
        1,
      );
      assert.equal(
        db.prepare("SELECT count(*) AS n FROM memory_citations").get()!.n,
        1,
      );
      assert.equal(calls, 2);

      // Reopen the opted-in service after L1 committed without embedding.
      // An explicit save also generates a chunk without an L1 callback.
      const saveKey = "e".repeat(64);
      await cli([
        "privacy",
        "bind-room",
        "--admission-key",
        saveKey,
        "--audience-json",
        JSON.stringify([principal]),
        "--owners-json",
        JSON.stringify([principal]),
        "--sender",
        principal,
      ]);
      const saved = "The winter lens is stored in the violet cabinet.";
      await cli([
        "record",
        "--explicit-write",
        "--admission-key",
        saveKey,
        "--completed-at-ms",
        "200",
        "--session-id",
        "explicit-embedding",
      ], "User:\nRemember: " + saved);
      await cli(
        ["vault", "write"],
        JSON.stringify({
          admission_key: saveKey,
          text: saved,
          evidence_quote: saved,
        }),
      );
      await Deno.writeTextFile(
        home + "/moon.toml",
        "[learning.l1]\nenabled = false\n",
      );
      assert.deepEqual(await cli(["learning", "embedding-ready"]), {
        ready: true,
      });
      const ready = async () =>
        (await cli(["learning", "embedding-ready"])).ready;
      db.prepare("UPDATE embedding_queue SET next_attempt_at_ms=?").run(
        Date.now() + 60000,
      );
      assert(!await ready());
      db.prepare(
        "UPDATE embedding_queue SET next_attempt_at_ms=NULL, lease_until_ms=?, claimed_by='fixture'",
      ).run(Date.now() + 60000);
      assert(!await ready());
      db.prepare("UPDATE embedding_queue SET lease_until_ms=1").run();
      assert(await ready());
      db.prepare(
        "UPDATE embedding_queue SET attempts=5,lease_until_ms=NULL,claimed_by=NULL",
      ).run();
      assert(!await ready());
      db.prepare("UPDATE embedding_queue SET attempts=0").run();
      const worker = __moonTest.MoonStdioClient.prototype;
      const originalRequest = worker.request;
      let requests = 0;
      worker.request = async (op: { op: string; limit: number }) => {
        assert.equal(op.op, "embed");
        const result = await cli([
          "embed",
          "--provider",
          "hash",
          "--limit",
          String(op.limit),
        ]);
        assert.equal(result.embedded, 2);
        requests++;
        return result;
      };
      try {
        await runService("recover-embeddings");
        assert.deepEqual(await cli(["learning", "embedding-ready"]), {
          ready: false,
        });
        await runService("recover-embeddings");
        assert.equal(requests, 1);
        assert.equal(calls, 2);
      } finally {
        worker.request = originalRequest;
      }
    } finally {
      db.close();
    }
  },
});
