import assert from "node:assert/strict";
import moon from "./index.js";

const reference = `moon:pub:${"ab".repeat(16)}:${"a".repeat(64)}`;
const other = `moon:pub:${"cd".repeat(16)}:${"b".repeat(64)}`;
const rowIdReference = "moon:pub:42:" + "a".repeat(64);
const hit = { reference, kind: "fact", excerpt: "The tide marker is amber." };
const publication = { reference, kind: "fact", text: hit.excerpt };
const current = { assertInvocationCurrent() {} };
type Guard = {
  assertInvocationCurrent?: () => void;
  memoryAudience?: { kind: string };
  assertMemoryAudienceCurrent?: () => void;
};
type Tool = {
  catalogMode: string;
  parameters: object;
  execute: (id: string, input: unknown, signal?: AbortSignal) => Promise<{
    content: { text: string }[];
    details: unknown;
  }>;
};
type Run = (
  argv: string[],
  options: { input?: string; signal?: AbortSignal },
) => unknown;

function register(engine?: string, run?: Run, home?: string | null) {
  const factories = new Map<string, (ctx: Guard) => Tool | null>();
  const hooks: string[] = [];
  const services: string[] = [];
  const engines: string[] = [];
  const providers: string[] = [];
  const commands: string[] = [];
  moon.register({
    config: {
      plugins: {
        slots: { contextEngine: engine, memory: "memory-core" },
        entries: {
          moon: {
            hooks: {
              allowConversationAccess: true,
              allowPromptInjection: true,
            },
          },
        },
      },
    },
    pluginConfig: {
      moonPath: "/synthetic/moon",
      moonHome: home === undefined ? "/synthetic/vault" : home,
    },
    runtime: {
      capabilities: ["channel-ingress-transform-v1"],
      system: {
        runCommandWithTimeout: run ??
          (() => assert.fail("Unexpected subprocess")),
      },
    },
    registerTool(
      factory: { contextVersion: number; create: (ctx: Guard) => Tool | null },
      options: { name: string; optional?: boolean; workspaceAccess: boolean },
    ) {
      assert.equal(factory.contextVersion, 2);
      if (
        ["moon_search", "moon_read", "moon_links", "moon_browse"].includes(
          options.name,
        )
      ) {
        assert.equal(options.workspaceAccess, false);
        assert(!options.optional);
      }
      factories.set(options.name, factory.create);
    },
    registerContextEngine(id: string) {
      engines.push(id);
    },
    registerCompactionProvider(provider: { id: string }) {
      providers.push(provider.id);
    },
    registerCommand(command: { name: string }) {
      commands.push(command.name);
    },
    on(name: string) {
      hooks.push(name);
    },
    registerService(service: { id: string }) {
      services.push(service.id);
    },
  });
  function create(name: string, ctx: Guard = current) {
    return factories.get(name)!(ctx);
  }
  return { create, hooks, services, engines, commands, providers };
}

function success(value: unknown) {
  return { code: 0, stdout: JSON.stringify(value), stderr: "" };
}

Deno.test("public vault tools register independently of the selected engine and its workers", () => {
  for (const engine of [undefined, "legacy", "another-engine", "moon"]) {
    const host = register(engine);
    for (
      const name of ["moon_search", "moon_read", "moon_links", "moon_browse"]
    ) {
      assert.equal(host.create(name)?.catalogMode, "direct-only");
      assert.equal(host.create(name, {}), null);
    }
    assert.deepEqual(host.engines, ["moon"]);
    assert.deepEqual(host.providers, ["moon-local"]);
    assert.deepEqual(host.commands, ["moonpublic"]);
    if (engine === "moon") {
      assert(host.hooks.includes("before_prompt_build"));
      assert(host.hooks.includes("before_channel_ingress"));
      assert.deepEqual(host.services, ["moon-local-embedding-worker"]);
    } else {
      assert.deepEqual(host.hooks, []);
      assert.deepEqual(host.services, []);
    }
  }
});

Deno.test("catalogue rebuilds reuse public schemas and bind each execution to its own authority", async () => {
  const host = register("legacy", () => success({ records: [] }));
  let firstActive = true;
  const first = host.create("moon_search", {
    assertInvocationCurrent() {
      if (!firstActive) throw new Error();
    },
  })!;
  const next = host.create("moon_search")!;
  firstActive = false;
  assert.equal(first.parameters, next.parameters);
  assert(Object.isFrozen(next.parameters));
  assert.notEqual(first.execute, next.execute);
  const query = { query: "synthetic" };
  await assert.rejects(first.execute("old", query), {
    message: "Moon vault invocation is no longer authorised.",
  });
  assert.deepEqual((await next.execute("new", query)).details, { records: [] });
});

Deno.test("regular tools request only the bounded public projection and return the exact CLI revision", async () => {
  const calls: { argv: string[]; input?: string }[] = [];
  const host = register("legacy", (argv, opts) => {
    calls.push({ argv, input: opts.input });
    return success(
      argv.includes("search") ? { records: [hit] } : { record: publication },
    );
  });
  const query = "--database /elsewhere 😀";
  for (const kind of [undefined, "owner-private", "conversation"]) {
    let seen = 0, audiences = 0;
    const ctx = {
      memoryAudience: kind ? { kind } : undefined,
      assertInvocationCurrent() {
        seen++;
      },
      assertMemoryAudienceCurrent: kind
        ? () => {
          audiences++;
        }
        : undefined,
    };
    const search = await host.create("moon_search", ctx)!.execute("call", {
      query,
    });
    const read = await host.create("moon_read", ctx)!.execute("call", {
      reference,
    });
    assert.deepEqual(JSON.parse(search.content[0].text), { records: [hit] });
    assert.deepEqual(JSON.parse(read.content[0].text), { record: publication });
    assert.deepEqual(read.details, { record: publication });
    assert.equal(seen, 4);
    assert.equal(audiences, kind ? 4 : 0);
    const base = [
      "/synthetic/moon",
      "--home",
      "/synthetic/vault",
      "--database",
      "/synthetic/vault/state/moon.sqlite",
      "--dimensions",
      "384",
      "--json",
      "vault",
    ];
    assert.deepEqual(calls.splice(0), [
      { argv: [...base, "search"], input: query },
      { argv: [...base, "read", "--reference", reference], input: undefined },
    ]);
  }
  const missing = register("legacy", () => success({ record: null }));
  assert.deepEqual(
    (await missing.create("moon_read")!.execute("call", { reference })).details,
    { record: null },
  );
});

Deno.test("public lookup rechecks invocation and destination after awaiting Moon, including cancellation", async () => {
  for (const revoke of ["invocation", "audience", "signal"]) {
    const controller = new AbortController();
    let revoked = false;
    const host = register("legacy", (_argv, options) => {
      assert.equal(options.signal, controller.signal);
      revoked = true;
      if (revoke === "signal") controller.abort();
      return success({ record: publication });
    });
    const guard = (type: string) => {
      if (revoked && revoke === type) {
        throw new Error("private host diagnostic");
      }
    };
    const read = host.create("moon_read", {
      memoryAudience: { kind: "owner-private" },
      assertInvocationCurrent: () => guard("invocation"),
      assertMemoryAudienceCurrent: () => guard("audience"),
    })!;
    await assert.rejects(
      read.execute("call", { reference }, controller.signal),
      {
        message: "Moon vault invocation is no longer authorised.",
      },
    );
  }
  const host = register("legacy");
  for (
    const ctx of [
      { ...current, memoryAudience: { kind: "conversation" } },
      {
        assertInvocationCurrent() {
          throw new Error("private diagnostic");
        },
      },
    ]
  ) {
    await assert.rejects(
      host.create("moon_search", ctx)!.execute("call", { query: "seaside" }),
      { message: "Moon vault invocation is no longer authorised." },
    );
  }
});

Deno.test("public lookup rejects oversized input, extra privileges and malformed references before execution", async () => {
  const host = register("legacy");
  for (
    const args of [
      { query: "  " },
      { query: "x", scope: "private" },
      { query: "x", audience: ["owner"] },
      { query: "💡".repeat(513) },
      { query: "\uD800" },
    ]
  ) {
    await assert.rejects(host.create("moon_search")!.execute("call", args), {
      message: "Invalid Moon vault arguments.",
    });
  }
  for (
    const args of [
      { reference: "--database" },
      { reference: rowIdReference },
      { reference, scope: "private" },
      { reference: reference.toUpperCase() },
    ]
  ) {
    await assert.rejects(host.create("moon_read")!.execute("call", args), {
      message: "Invalid Moon vault arguments.",
    });
  }
  const calls: (string | undefined)[] = [];
  const limit = register("legacy", (_argv, opts) => {
    calls.push(opts.input);
    return success({ records: [] });
  });
  const query = "💡".repeat(512);
  await limit.create("moon_search")!.execute("call", { query });
  assert.deepEqual(calls, [query]);
});

Deno.test("vault result validation rejects extra fields, wrong revisions and over-budget data", async () => {
  const invalid = { message: "Moon returned an invalid public vault result." };
  for (
    const payload of [
      { records: [{ ...hit, owner: "private" }] },
      { records: [{ ...hit, reference: rowIdReference }] },
      { records: Array(6).fill(hit) },
      { records: [{ ...hit, excerpt: "🌿".repeat(321) }] },
      { records: [], restrictedCount: 2 },
    ]
  ) {
    const tool = register("legacy", () => success(payload)).create(
      "moon_search",
    )!;
    await assert.rejects(tool.execute("call", { query: "plant" }), invalid);
  }
  for (
    const record of [
      { ...publication, reference: other },
      { ...publication, text: "😀".repeat(2049) },
      { ...publication, kind: "private" },
      { ...publication, receipts: ["sensitive"] },
    ]
  ) {
    const tool = register("legacy", () => success({ record })).create(
      "moon_read",
    )!;
    await assert.rejects(tool.execute("call", { reference }), invalid);
  }
});

Deno.test("a vault command failure never passes through stderr or an ambient database", async () => {
  const offline = register(
    "legacy",
    () => ({ code: 1, stdout: "sensitive", stderr: "sensitive" }),
  );
  await assert.rejects(
    offline.create("moon_read")!.execute("call", { reference }),
    { message: "Moon public vault lookup failed." },
  );
  const unconfigured = register("legacy", undefined, null);
  await assert.rejects(
    unconfigured.create("moon_read")!.execute("call", { reference }),
    { message: "Configure the Moon plugin's moonHome before a vault lookup." },
  );
});

Deno.test("public links require a reviewed direction, both public citations and current invocation authority", async () => {
  const citations = [{ reference, quote: "Rowan reports seven." }, {
    reference: other,
    quote: "Bill reports eight.",
  }];
  const link = {
    direction: "outgoing",
    kind: "contradicts",
    basis: "inferred",
    disposition: "unresolved",
    reference: other,
    citations,
  };
  const matches = { records: [{ ...hit, links: [link] }] };
  const search = register("legacy", () => success(matches)).create(
    "moon_search",
  )!;
  assert.deepEqual(
    (await search.execute("call", { query: "tide" })).details,
    matches,
  );
  for (
    const links of [
      [link, link, link],
      [{ ...link, disposition: "supported" }],
      [{ ...link, citations: [...citations].reverse() }],
    ]
  ) {
    const malformed = register(
      "legacy",
      () => success({ records: [{ ...hit, links }] }),
    ).create("moon_search")!;
    await assert.rejects(
      malformed.execute("call", { query: "tide" }),
      /invalid public vault result/,
    );
  }
  const host = register("legacy", (args) => {
    assert.deepEqual(args.slice(-4), [
      "vault",
      "links",
      "--reference",
      reference,
    ]);
    return success({ links: [link] });
  });
  assert.deepEqual(
    (await host.create("moon_links")!.execute("call", { reference })).details,
    { links: [link] },
  );
  for (
    const unsafe of [
      { ...link, citations: [...citations].reverse() },
      { ...link, reference: "moon:rev:" + "f".repeat(32) },
      { ...link, private_title: "should never cross" },
      { ...link, disposition: "certain" },
      {
        ...link,
        citations: [{ reference, quote: "x".repeat(513) }, citations[1]],
      },
    ]
  ) {
    const bad = register("legacy", () => success({ links: [unsafe] }));
    await assert.rejects(
      bad.create("moon_links")!.execute("call", { reference }),
      /invalid public vault result/,
    );
  }
  let current = true;
  const moving = register("legacy", () => {
    current = false;
    return success({ links: [link] });
  });
  await assert.rejects(
    moving.create("moon_links", {
      assertInvocationCurrent() {
        assert(current);
      },
    })!.execute("call", { reference }),
    /no longer authorised/,
  );
});

Deno.test("category browsing returns current public originals and rejects an untrusted projection", async () => {
  const category = {
    reference: `moon:cat:${"f".repeat(32)}`,
    name: "Calibration",
    members: [{ reference, excerpt: "Use the amber card." }],
  };
  const tool = (categories: unknown[]) =>
    register("legacy", (argv, options) => {
      assert.deepEqual(argv.slice(-2), ["vault", "browse"]);
      assert.equal(options.input, "Calibration");
      return success({ categories, next_after: null });
    }).create("moon_browse")!;
  assert.deepEqual(
    (await tool([category]).execute("call", { query: "Calibration" })).details,
    { categories: [category], next_after: null },
  );
  for (
    const invalid of [{ ...category, private_scope: "x" }, {
      ...category,
      members: [{
        reference: "moon:rev:" + "a".repeat(32),
        excerpt: "invalid",
      }],
    }, { ...category, name: "x".repeat(121) }]
  ) {
    await assert.rejects(
      tool([invalid]).execute("call", { query: "Calibration" }),
      /invalid public vault result/,
    );
  }
  await assert.rejects(
    tool([]).execute("call", { query: "x".repeat(129) }),
    /Invalid Moon vault arguments/,
  );
});

Deno.test("browse pagination forwards the opaque cursor and validates continuation", async () => {
  const cursor = "moon:cat:" + "1".repeat(32);
  const categories = [2, 3, 4, 5, 6].map((n) => ({
    reference: "moon:cat:" + String(n).repeat(32),
    name: "Calibration " + n,
    members: [{ reference, excerpt: "A calibration record." }],
  }));
  const next = categories[4].reference;
  const page = (next_after: string) =>
    register("legacy", (argv, options) => {
      assert.deepEqual(argv.slice(-4), ["vault", "browse", "--after", cursor]);
      assert.equal(options.input, "Calibration");
      return success({ categories, next_after });
    }).create("moon_browse")!;
  const input = { query: "Calibration", after: cursor };
  assert.deepEqual((await page(next).execute("call", input)).details, {
    categories,
    next_after: next,
  });
  await assert.rejects(
    page(cursor).execute("call", input),
    /invalid public vault result/,
  );
  await assert.rejects(
    page(next).execute("call", { ...input, after: reference }),
    /Invalid Moon vault arguments/,
  );
});
