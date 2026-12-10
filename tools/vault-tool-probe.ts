// Run against the selected OpenClaw launcher and Moon binary in a fresh profile.
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { postVaultGateway, startVaultGateway } from "./vault-probe-gateway.ts";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import {
  PRIVATE_MARKER,
  PRIVATE_QUERY,
  PUBLIC_QUERY,
  PUBLIC_TEXT,
  seedVaultCorpus,
  WITHDRAWN_MARKER,
  WITHDRAWN_QUERY,
} from "./vault-probe-corpus.ts";

const tool = "moon_vault_probe";
const model = "vault-tool-fixture";
const queries = [PUBLIC_QUERY, PRIVATE_QUERY, WITHDRAWN_QUERY];
const ordinary = "What is three plus four?";
type Receipt = { hostAudience: string; count: number };
type Exchange = {
  query: string;
  receipt?: Receipt;
  nativeSearchAdvertised?: boolean;
  calls: number;
};

function containsRestrictedMarker(packet: unknown) {
  const text = JSON.stringify(packet);
  return text.includes(PRIVATE_MARKER) || text.includes(WITHDRAWN_MARKER);
}

// Validate the same fixed facts at both boundaries: what HTTP receives and
// what the answering model receives in its subsequent tool-result turn.
function readReceipt(
  text: string,
  query: string,
  publicDocumentId: number,
): Receipt {
  let data;
  try {
    data = JSON.parse(text);
  } catch {
    throw new Error("Invalid fixture receipt");
  }
  const expected = query === PUBLIC_QUERY ? 1 : 0;
  if (
    !Array.isArray(data?.records) || data.records.length !== expected ||
    (expected === 1 &&
      (data.records[0]?.text !== PUBLIC_TEXT ||
        data.records[0]?.id !== publicDocumentId)) ||
    !["absent", "owner-private", "conversation"].includes(data.hostAudience)
  ) throw new Error("Unexpected fixture result");
  return { hostAudience: data.hostAudience, count: data.records.length };
}

function summarise(receipts: Receipt[]) {
  return {
    published_matches: receipts[0].count,
    private_matches: receipts[1].count,
    withdrawn_matches: receipts[2].count,
    host_audiences: receipts.map((r) => r.hostAudience),
  };
}

function toolModel(publicDocumentId: number) {
  const exchanges = queries.map((query): Exchange => ({
    query,
    calls: 0,
  }));
  let failure: string | undefined;
  let ordinaryCalls = 0;
  function reject(reason: string) {
    failure ??= reason;
    return new Response(null, { status: 422 });
  }
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async (req) => {
      if (
        new URL(req.url).pathname !== "/v1/chat/completions" ||
        req.method !== "POST"
      ) return new Response(null, { status: 404 });
      const body = await req.json().catch(() => null);
      if (
        body?.model !== model || !Array.isArray(body.messages)
      ) return new Response(null, { status: 400 });
      if (containsRestrictedMarker(body)) {
        return reject("restricted fixture appeared in model input");
      }
      const toolNames: string[] = (body.tools ?? []).map((
        t: { function?: { name: string } },
      ) => t.function?.name);
      if (
        body.messages.some((m: { role: string; content: unknown }) =>
          m.role === "user" && textOf(m.content).includes(ordinary)
        )
      ) {
        ordinaryCalls++;
        if (
          ordinaryCalls !== 1 || !toolNames.includes(tool) ||
          body.messages.some((m: { role: string }) => m.role === "tool")
        ) {
          return reject("unexpected work on an ordinary turn");
        }
        return fixtureCompletion(model, { content: "Seven." }, body.stream);
      }
      const exchange = exchanges.find(({ query }) =>
        body.messages.some((m: { role: string; content: unknown }) =>
          m.role === "user" && textOf(m.content).includes(query)
        )
      );
      if (!exchange || exchange.calls >= 2) {
        return reject(
          exchange
            ? "unexpected extra tool or model call"
            : "unknown source question",
        );
      }
      exchange.calls++;
      const result = body.messages.findLast((m: { role: string }) =>
        m.role === "tool"
      );
      if (!result) {
        exchange.nativeSearchAdvertised = toolNames.includes("memory_search");
        if (
          !toolNames.includes(tool)
        ) {
          return reject("tool absent from model catalog");
        }
        return fixtureCompletion(model, {
          tool_calls: [{
            index: 0,
            id: "vault_call",
            type: "function",
            function: {
              name: tool,
              arguments: JSON.stringify({ query: exchange.query }),
            },
          }],
        }, body.stream);
      }
      // The harness can normalise a provider's tool call ID before replaying
      // history. Match the actual pair exposed to the next model invocation.
      const requested = body.messages.some((
        m: {
          role: string;
          tool_calls?: { id: string; function: { name: string } }[];
        },
      ) =>
        m.role === "assistant" &&
        m.tool_calls?.some((c) =>
          c.id === result.tool_call_id && c.function?.name === tool
        )
      );
      if (!requested) {
        return reject("unrelated tool result");
      }
      try {
        exchange.receipt = readReceipt(
          textOf(result.content),
          exchange.query,
          publicDocumentId,
        );
      } catch {
        return reject("unexpected tool receipt at model");
      }
      return fixtureCompletion(model, {
        content: "Verified vault tool receipt.",
      }, body.stream);
    },
  );
  return {
    server,
    exchanges,
    ordinaryCalls: () => ordinaryCalls,
    stage: () => failure ?? "no fixture error",
    url: "http://127.0.0.1:" + server.addr.port + "/v1",
  };
}

async function run(
  node: string,
  launcher: string,
  moonPath: string,
  root: string,
  memorySlot: "none" | "memory-core",
) {
  const fixture = fileURLToPath(
    new URL("./fixtures/vault-tool/", import.meta.url),
  );
  const moonHome = join(root, "moon");
  const { publicDocumentId } = await seedVaultCorpus(moonPath, moonHome);
  const toolBinary = join(root, "probe-moon");
  await Deno.symlink(moonPath, toolBinary);
  const plugin = "moon-vault-probe";
  const native = memorySlot === "memory-core";
  const scripted = toolModel(publicDocumentId);
  try {
    const gateway = await startVaultGateway({
      root,
      node,
      launcher,
      config: {
        gateway: {
          http: { endpoints: { chatCompletions: { enabled: true } } },
        },
        plugins: {
          allow: native
            ? [plugin, "openai", "memory-core"]
            : [plugin, "openai"],
          slots: { contextEngine: "legacy", memory: memorySlot },
          load: { paths: [fixture] },
          entries: {
            [plugin]: {
              enabled: true,
              config: { moonHome, moonPath: toolBinary },
            },
          },
        },
        tools: {
          allow: native ? [tool, "memory_search", "memory_get"] : [tool],
        },
        models: fixtureModels(scripted.url, model),
        agents: {
          defaults: {
            model: { primary: "fixture/" + model, fallbacks: [] },
            memorySearch: {
              enabled: native,
              provider: "none",
              fallback: "none",
            },
          },
        },
      },
    });
    try {
      const host = gateway.version;
      const invoke = (path: string, args: object) =>
        postVaultGateway(gateway, path, args, scripted.stage);
      const direct = [];
      for (const query of queries) {
        const packet = await invoke("/tools/invoke", { tool, args: { query } });
        if (
          !packet.ok || packet.result?.details?.visibility !== "public" ||
          containsRestrictedMarker(packet)
        ) {
          throw new Error("Expected public-only tool result");
        }
        direct.push(
          readReceipt(packet.result.content[0].text, query, publicDocumentId),
        );
        const chat = await invoke("/v1/chat/completions", {
          model: "openclaw",
          user: crypto.randomUUID(),
          messages: [{ role: "user", content: "Look up " + query + "." }],
        });
        if (
          chat.choices?.[0]?.message?.content?.trim() !==
            "Verified vault tool receipt."
        ) {
          throw new Error("Missing verified answer");
        }
      }
      const agentReceipts = scripted.exchanges.map((e) => {
        if (e.calls !== 2 || !e.receipt) {
          throw new Error("Unexpected model calls");
        }
        return e.receipt;
      });
      // Only this synthetic profile uses the link. Removing it makes a vault
      // call unavailable while the registered tool stays in the agent catalog.
      await Deno.remove(toolBinary);
      const ordinaryReply = await invoke("/v1/chat/completions", {
        model: "openclaw",
        user: crypto.randomUUID(),
        messages: [{ role: "user", content: ordinary }],
      });
      if (
        ordinaryReply.choices?.[0]?.message?.content?.trim() !== "Seven." ||
        scripted.ordinaryCalls() !== 1
      ) {
        throw new Error("Ordinary reply failed with the test vault offline");
      }
      return {
        host,
        route: "loopback-operator-http",
        context_engine: "legacy",
        memory_slot: memorySlot,
        native_memory_search: native ? "keyword-only" : "disabled",
        direct: summarise(direct),
        ordinary_with_vault_offline: {
          model_calls: scripted.ordinaryCalls(),
          answer: "Seven.",
        },
        agent_turns: {
          ...summarise(agentReceipts),
          native_search_advertised: scripted.exchanges.map((e) =>
            e.nativeSearchAdvertised
          ),
        },
      };
    } finally {
      await gateway.stop();
    }
  } finally {
    await scripted.server.shutdown();
  }
}

if (import.meta.main) {
  const [nodeArg, hostArg, moonArg, memorySlot = "none"] = Deno.args;
  if (
    Deno.args.length < 3 || Deno.args.length > 4 ||
    (memorySlot !== "none" && memorySlot !== "memory-core")
  ) {
    throw new Error(
      "Usage: vault-tool-probe.ts ABS_NODE ABS_OPENCLAW_MJS ABS_MOON [none|memory-core]",
    );
  }
  const [node, launcher, moon] = await Promise.all(
    [nodeArg, hostArg, moonArg].map((p) => Deno.realPath(p)),
  );
  const root = await Deno.makeTempDir({ prefix: "moon-vault-tool-" });
  try {
    console.log(
      JSON.stringify(await run(node, launcher, moon, root, memorySlot)),
    );
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}
