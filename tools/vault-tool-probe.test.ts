import probe from "./fixtures/vault-tool/index.js";

// Factory and timing controls are synthetic. The executable probe exercises
// the installed Gateway's real invocation and Rust's public visibility filter.
type Context = {
  memoryAudience?: { kind: string };
  assertInvocationCurrent?: () => void;
  assertMemoryAudienceCurrent?: () => void;
};
type Run = (argv: string[]) => Promise<{ code: number; stdout: string }>;
type Factory = (ctx: Context) => null | {
  execute: (
    id: string,
    args: { query: string },
    signal?: AbortSignal,
  ) => Promise<{
    content: { text: string }[];
    details: { hostAudience: string };
  }>;
};
const publicResult = {
  code: 0,
  stdout: '{"public_only":true,"candidates":[]}',
};
function factory(run: Run): Factory {
  let create: Factory | undefined;
  probe.register({
    pluginConfig: { moonHome: "/synthetic/home", moonPath: "/synthetic/moon" },
    runtime: { system: { runCommandWithTimeout: run } },
    registerTool(def: { contextVersion: number; create: Factory }) {
      if (def.contextVersion !== 2) throw new Error("Expected a V2 tool");
      create = def.create;
    },
  });
  if (!create) throw new Error("Probe tool was not registered");
  return create;
}
async function refuses(task: Promise<unknown>, message: string) {
  try {
    await task;
  } catch (error) {
    if (error instanceof Error && error.message === message) return;
    throw error;
  }
  throw new Error("Unexpected disclosure");
}

Deno.test("vault probe never offers a factory result without invocation authority", () => {
  const create = factory(() => Promise.resolve(publicResult));
  if (create({}) !== null) throw new Error("Unexpected tool");
});

Deno.test("missing and host-selected audiences both use the empty Rust reader set", async () => {
  for (const kind of [undefined, "owner-private", "conversation"]) {
    let checks = 0;
    let audienceChecks = 0;
    const create = factory((args) => {
      if (args[args.indexOf("--audience-json") + 1] !== "[]") {
        throw new Error("Widened access");
      }
      return Promise.resolve(publicResult);
    });
    const tool = create({
      memoryAudience: kind === undefined ? undefined : { kind },
      assertInvocationCurrent: () => {
        checks++;
      },
      assertMemoryAudienceCurrent: kind === undefined ? undefined : () => {
        audienceChecks++;
      },
    });
    const result = await tool?.execute("fixture", { query: "fixture" });
    if (
      checks !== 2 || audienceChecks !== (kind ? 2 : 0) ||
      JSON.parse(result!.content[0].text).records.length !== 0
    ) {
      throw new Error("Missing guarded result");
    }
  }
});

Deno.test("vault probe withholds a result after either host guard is revoked", async () => {
  for (const guard of ["invocation", "audience"]) {
    let revoked = false;
    const create = factory(async () => {
      await Promise.resolve();
      revoked = true;
      return publicResult;
    });
    const check = (current: string) => {
      if (revoked && guard === current) throw new Error("Revoked");
    };
    const tool = create({
      memoryAudience: { kind: "conversation" },
      assertInvocationCurrent: () => check("invocation"),
      assertMemoryAudienceCurrent: () => check("audience"),
    });
    await refuses(tool!.execute("fixture", { query: "fixture" }), "Revoked");
  }
});

Deno.test("declared audience without a currency guard fails before a database call", async () => {
  const create = factory(() => {
    throw new Error("Unexpected database call");
  });
  const tool = create({
    memoryAudience: { kind: "owner-private" },
    assertInvocationCurrent() {},
  });
  await refuses(
    tool!.execute("fixture", { query: "fixture" }),
    "Audience currency unavailable",
  );
});

Deno.test("vault probe rejects a packet outside the published collection", async () => {
  const create = factory(() =>
    Promise.resolve({
      code: 0,
      stdout: '{"public_only":false,"candidates":[]}',
    })
  );
  const tool = create({ assertInvocationCurrent() {} });
  await refuses(
    tool!.execute("fixture", { query: "fixture" }),
    "Expected a public packet",
  );
});
