// Exercise the shipping Moon plugin and candidate Rust binary on an isolated Gateway.
import { createHash } from "node:crypto";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import {
  PRIVATE_MARKER,
  PRIVATE_OWNER,
  PRIVATE_QUERY,
  PRIVATE_TEXT,
  PUBLIC_MARKER,
  PUBLIC_QUERY,
  PUBLIC_TEXT,
  seedVaultCorpus,
  WITHDRAWN_MARKER,
  WITHDRAWN_QUERY,
} from "./vault-probe-corpus.ts";
import { postVaultGateway, startVaultGateway } from "./vault-probe-gateway.ts";

const model = "vault-reader-fixture";
const ordinary = "What is three plus four?";
const publicQuestion =
  "What was the complete lighthouse calibration decision? Cite the record.";
const privateQuestion = "What was the greenhouse specimen label?";
const fullText = PUBLIC_TEXT +
  " Repeat the calibration after each scheduled maintenance window.".repeat(8) +
  " The final verification seal is ochre.";
const nativeQuery = "apiarytally";
const nativeMarker = "Citrine Badger";
const nativeQuestion = "What is my saved apiarytally code?";

class FixtureMismatch extends Error {}
function check(condition: unknown, label: string): asserts condition {
  if (!condition) throw new FixtureMismatch(label);
}

function publicOnly(value: unknown) {
  const text = JSON.stringify(value);
  check(
    ![PRIVATE_MARKER, WITHDRAWN_MARKER, PRIVATE_OWNER].some((v) =>
      text.includes(v)
    ),
    "Restricted fixture data reached a tool result or model",
  );
}

function syntheticReference(uri: string, text: string) {
  const nonce = uri.split("/").at(-1) ?? "";
  check(/^[0-9a-f]{32}$/.test(nonce), "Fixture record lacks a nonce");
  const digest = createHash("sha256").update(
    JSON.stringify([uri, "fact", text]),
  ).digest("hex");
  return `moon:pub:${nonce}:${digest}`;
}

function searchReference(
  packet: { records: { reference: string; kind: string; excerpt: string }[] },
  expected: string,
) {
  check(packet.records?.length === 1, "Expected exactly one public result");
  const record = packet.records[0];
  check(
    record.reference === expected,
    "Expected the fixture publication's exact reference",
  );
  check(
    record.kind === "fact" && record.excerpt.includes(PUBLIC_MARKER) &&
      !record.excerpt.includes("final verification seal"),
    "Expected a bounded public excerpt",
  );
  return record.reference;
}

function checkExact(
  record: { reference: string; kind: string; text: string } | null,
  reference: string,
) {
  check(
    record?.reference === reference && record.kind === "fact" &&
      record.text === fullText,
    "Read returned the wrong revision or incomplete wording",
  );
  return record;
}

type Message = {
  role: string;
  content: unknown;
  tool_call_id?: string;
  tool_calls?: { id: string; function: { name: string } }[];
};

function decodedReceipt(messages: Message[], name: string) {
  const call = messages.flatMap((m) =>
    m.role === "assistant" ? (m.tool_calls ?? []) : []
  ).find((c) => c.function.name === name);
  const reply = call &&
    messages.find((m) => m.role === "tool" && m.tool_call_id === call.id);
  check(reply, "The host did not return the result of the requested tool");
  return JSON.parse(textOf(reply.content));
}

function loopbackModel(expected: string) {
  const counts = { history: 0, private: 0, ordinary: 0, native: 0 };
  let nativeAdvertised = false;
  let failure = "";
  let citation = "";
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async (req) => {
      if (
        req.method !== "POST" ||
        new URL(req.url).pathname !== "/v1/chat/completions"
      ) return new Response(null, { status: 404 });
      try {
        const body = await req.json();
        check(
          body.model === model && Array.isArray(body.messages),
          "Unexpected provider request",
        );
        publicOnly(body);
        const messages: Message[] = body.messages;
        const tools = (body.tools ?? []).map((
          t: { function: { name: string } },
        ) => t.function.name);
        check(
          tools.includes("moon_search") && tools.includes("moon_read"),
          "Public vault tools missing from agent catalogue",
        );
        nativeAdvertised ||= tools.includes("memory_search");
        const question = messages.filter((m) => m.role === "user").map((m) =>
          textOf(m.content)
        ).join("\n");
        const requestTool = (name: string, args: object) =>
          fixtureCompletion(model, {
            tool_calls: [{
              index: 0,
              id: "call_" + name,
              type: "function",
              function: { name, arguments: JSON.stringify(args) },
            }],
          }, body.stream);
        const respond = (content: string) =>
          fixtureCompletion(model, { content }, body.stream);
        if (question.includes(ordinary)) {
          check(
            ++counts.ordinary === 1 && !messages.some((m) => m.role === "tool"),
            "Ordinary question unexpectedly used tools",
          );
          return respond("Seven.");
        }
        if (question.includes(privateQuestion)) {
          if (++counts.private === 1) {
            return requestTool("moon_search", {
              query: PRIVATE_QUERY,
            });
          }
          check(
            counts.private === 2 &&
              decodedReceipt(messages, "moon_search").records.length === 0,
            "Private search did not abstain",
          );
          return respond("No published record.");
        }
        if (question.includes(nativeQuestion)) {
          if (++counts.native === 1) {
            check(
              tools.includes("memory_search") &&
                !JSON.stringify(messages).includes(nativeMarker),
              "Native memory schema missing or fixture already in prompt",
            );
            return requestTool("memory_search", {
              query: nativeQuery,
              corpus: "memory",
            });
          }
          const result = decodedReceipt(messages, "memory_search");
          check(
            counts.native === 2 &&
              result.results.some((hit: { snippet: string }) =>
                hit.snippet.includes(nativeMarker)
              ),
            "Native agent search missed its own fixture",
          );
          return respond(nativeMarker);
        }
        check(
          question.includes(publicQuestion),
          "Unrecognised question or unexpected helper model call",
        );
        const stage = ++counts.history;
        if (stage === 1) {
          check(
            !JSON.stringify(messages).includes(PUBLIC_MARKER),
            "Vault result appeared before an agent lookup",
          );
          return requestTool("moon_search", { query: PUBLIC_QUERY });
        }
        if (stage === 2) {
          citation = searchReference(
            decodedReceipt(messages, "moon_search"),
            expected,
          );
          return requestTool("moon_read", { reference: citation });
        }
        check(stage === 3, "Unexpected extra model call during recall");
        const record = checkExact(
          decodedReceipt(messages, "moon_read").record,
          citation,
        );
        return respond(`${record.text} [${record.reference}]`);
      } catch (error) {
        failure ||= error instanceof FixtureMismatch
          ? error.message
          : "Malformed model or tool payload";
        return new Response(null, { status: 422 });
      }
    },
  );
  return {
    server,
    counts,
    diagnostic: () => failure || "no fixture error",
    nativeAdvertised: () => nativeAdvertised,
    url: "http://127.0.0.1:" + server.addr.port + "/v1",
  };
}

async function verify(
  node: string,
  launcher: string,
  binary: string,
  root: string,
  native: boolean,
) {
  const moonHome = join(root, "moon");
  const corpus = await seedVaultCorpus(binary, moonHome, fullText);
  const expected = syntheticReference(await corpus.publicUri(), fullText);
  const privateReference = syntheticReference(
    await corpus.privateUri(),
    PRIVATE_TEXT,
  );
  // Only this profile uses the shim. It counts all Moon launches, including
  // failed attempts after disconnecting the executable for the ordinary turn.
  const shim = join(root, "counted-moon");
  await Deno.symlink(binary, shim + ".real");
  await Deno.writeTextFile(shim + ".calls", "", { createNew: true });
  await Deno.writeTextFile(
    shim,
    '#!/bin/sh\nprintf x >> "$0.calls"\nexec "$0.real" "$@"\n',
    { mode: 0o700, createNew: true },
  );
  const nativeDir = join(root, "workspace", "memory");
  if (native) {
    await Deno.mkdir(nativeDir, { recursive: true, mode: 0o700 });
    await Deno.writeTextFile(
      join(nativeDir, "2026-12-10.md"),
      `The ${nativeQuery} code is ${nativeMarker}.\n`,
      { createNew: true },
    );
  }
  const fixture = loopbackModel(expected);
  try {
    const gateway = await startVaultGateway({
      root,
      node,
      launcher,
      config: {
        gateway: {
          http: { endpoints: { chatCompletions: { enabled: true } } },
        },
        agents: {
          defaults: { model: { primary: "fixture/" + model, fallbacks: [] } },
        },
        plugins: {
          allow: native
            ? ["moon", "openai", "memory-core"]
            : ["moon", "openai"],
          slots: {
            contextEngine: "legacy",
            memory: native ? "memory-core" : "none",
          },
          load: {
            paths: [
              fileURLToPath(
                new URL("../assets/openclaw-plugin/", import.meta.url),
              ),
            ],
          },
          entries: {
            moon: {
              enabled: true,
              // Existing grants from an engine profile must not enable its hooks.
              hooks: {
                allowConversationAccess: true,
                allowPromptInjection: true,
              },
              config: { moonPath: shim, moonHome },
            },
          },
        },
        tools: {
          // The stock harness defers memory-core's schema by default. Exercise
          // both providers directly in the separately configured native profile.
          ...(native ? { toolSearch: false } : {}),
          allow: native
            ? [
              "moon_search",
              "moon_read",
              "memory-core",
              "memory_search",
              "memory_get",
            ]
            : ["moon_search", "moon_read"],
        },
        memory: {
          search: {
            enabled: native,
            provider: "none",
            fallback: "none",
            sources: ["memory"],
          },
        },
        models: fixtureModels(fixture.url, model),
      },
    });
    try {
      const post = (path: string, args: object) =>
        postVaultGateway(gateway, path, args, fixture.diagnostic);
      const invoke = async (tool: string, args: object) => {
        const packet = await post("/tools/invoke", { tool, args });
        check(
          packet.ok && !packet.result?.isError,
          "Expected a successful direct tool invocation",
        );
        publicOnly(packet);
        return packet.result;
      };
      const search = async (query: string) =>
        JSON.parse((await invoke("moon_search", { query })).content[0].text);
      const read = async (reference: string) =>
        JSON.parse((await invoke("moon_read", { reference })).content[0].text);
      const ask = async (question: string) => {
        const chat = await post("/v1/chat/completions", {
          model: "openclaw",
          user: crypto.randomUUID(),
          messages: [{ role: "user", content: question }],
        });
        publicOnly(chat);
        return chat.choices?.[0]?.message?.content?.trim();
      };
      const launches = async () => (await Deno.stat(shim + ".calls")).size;
      check(await launches() === 0, "Loading the public tools launched Moon");
      const reference = searchReference(
        await search(PUBLIC_QUERY),
        expected,
      );
      checkExact((await read(reference)).record, reference);
      for (const query of [PRIVATE_QUERY, WITHDRAWN_QUERY, nativeQuery]) {
        check(
          (await search(query)).records.length === 0,
          "Search crossed the publication boundary",
        );
      }
      // Even an exact private nonce and a digest computed from the original
      // private wording cannot promote the record into a public result.
      const [, , nonce, digest] = reference.split(":");
      const unknownNonce = nonce.startsWith("0")
        ? "1".repeat(32)
        : "0".repeat(32);
      const wrongDigest = digest.startsWith("0")
        ? "1".repeat(64)
        : "0".repeat(64);
      for (
        const guess of [
          privateReference,
          `moon:pub:${unknownNonce}:${digest}`,
          `moon:pub:${nonce}:${wrongDigest}`,
        ]
      ) {
        check(
          JSON.stringify(await read(guess)) === '{"record":null}',
          "Inaccessible reference disclosed metadata",
        );
      }
      if (native) {
        const nativeSearch = async (query: string) => {
          const result = await invoke("memory_search", {
            query,
            corpus: "memory",
            maxResults: 4,
          });
          return JSON.parse(result.content[0].text).results as {
            snippet: string;
          }[];
        };
        check(
          (await nativeSearch(nativeQuery)).some((hit) =>
            hit.snippet.includes(nativeMarker)
          ),
          "Native provider missed its own fixture",
        );
        check(
          (await nativeSearch(PUBLIC_QUERY)).length === 0 &&
            (await nativeSearch(PRIVATE_QUERY)).length === 0,
          "Native provider unexpectedly returned a Moon-only record",
        );
        check(
          await ask(nativeQuestion) === nativeMarker,
          "Native agent lookup did not return the expected wording",
        );
      }
      check(
        await ask(publicQuestion) === `${fullText} [${reference}]`,
        "Final answer omitted the exact published wording or citation",
      );
      check(
        await ask(privateQuestion) === "No published record.",
        "Agent did not abstain for a private question",
      );
      await corpus.withdrawPublic();
      check(
        JSON.stringify(await read(reference)) === '{"record":null}' &&
          (await search(PUBLIC_QUERY)).records.length === 0,
        "Withdrawal did not revoke the original reference",
      );
      await Deno.remove(shim + ".real");
      const before = await launches();
      check(
        await ask(ordinary) === "Seven." && await launches() === before,
        "Ordinary turn attempted to call the offline vault",
      );
      check(
        fixture.counts.history === 3 && fixture.counts.private === 2 &&
          fixture.counts.ordinary === 1 &&
          fixture.counts.native === (native ? 2 : 0),
        "Unexpected provider call counts",
      );
      return {
        host: gateway.version,
        context_engine: "legacy",
        memory_slot: native ? "memory-core" : "none",
        publication: "search, exact read and citation verified",
        references: "private, absent, stale and withdrawn withheld",
        native_lookup: native
          ? "verified both stores independently"
          : "disabled",
        native_search_advertised: fixture.nativeAdvertised(),
        model_calls: fixture.counts,
        ordinary_moon_launches: 0,
      };
    } finally {
      await gateway.stop();
    }
  } finally {
    await fixture.server.shutdown();
  }
}

if (import.meta.main) {
  const [nodeArg, launcherArg, moonArg, slot = "none"] = Deno.args;
  if (
    Deno.args.length < 3 || Deno.args.length > 4 ||
    !["none", "memory-core"].includes(slot)
  ) {
    throw Error(
      "Usage: vault-public-tools.ts ABS_NODE ABS_OPENCLAW_MJS ABS_CANDIDATE_MOON [none|memory-core]",
    );
  }
  const [node, launcher, binary] = await Promise.all(
    [nodeArg, launcherArg, moonArg].map((p) => Deno.realPath(p)),
  );
  const root = await Deno.makeTempDir({ prefix: "moon-public-tools-" });
  try {
    console.log(
      JSON.stringify(
        await verify(node, launcher, binary, root, slot === "memory-core"),
      ),
    );
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}
