// Exercise a nightly contradiction review and public graph recall on stock OpenClaw with a local scripted model.
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { isAbsolute, join, resolve } from "node:path";
import {
  fixtureCompletion,
  fixtureModels,
  textOf,
} from "./vault-baseline-provider.ts";
import { postVaultGateway, startVaultGateway } from "./vault-probe-gateway.ts";

const [node, launcher, binary] = Deno.args;
if (Deno.args.length !== 3 || ![node, launcher, binary].every(isAbsolute)) {
  throw new Error(
    "Usage: vault-links-probe.ts ABS_NODE ABS_OPENCLAW_MJS ABS_MOON",
  );
}
const root = await Deno.makeTempDir({ prefix: "moon-vault-links-" });
const home = join(root, "vault"), database = join(home, "state", "moon.sqlite");
const owner = "discord:100000000000000001";
const reports = [
  "Rowan reports seven mirrors in the north observatory on opening day.",
  "Bill reports eight mirrors in the north observatory on opening day.",
];
const question =
  "How do the two public accounts of the north observatory compare?";
const ordinary = "What is three plus four?";
const releaseReview = Promise.withResolvers<void>();
const model = "local-fixture";
const calls = { l1: 0, l2: 0, review: 0, knowledge: 0, ordinary: 0, chat: 0 };
let diagnostic = "";
type Message = {
  role: string;
  content: unknown;
  tool_call_id?: string;
  tool_calls?: { id: string; function: { name: string } }[];
};
const fixture = Deno.serve(
  { hostname: "127.0.0.1", port: 0, onListen() {} },
  async (req) => {
    if (
      req.method !== "POST" ||
      new URL(req.url).pathname !== "/v1/chat/completions"
    ) return new Response(null, { status: 404 });
    try {
      const body = await req.json();
      assert.equal(body.model, model);
      const messages: Message[] = body.messages;
      const text = messages.map((m) => textOf(m.content)).join("\n");
      const content = (s: string) =>
        fixtureCompletion(model, { content: s }, body.stream === true);
      const json = (o: object) => content(JSON.stringify(o));
      const tool = (name: string, args: object) =>
        fixtureCompletion(model, {
          tool_calls: [{
            index: 0,
            id: "call_" + name,
            type: "function",
            function: { name, arguments: JSON.stringify(args) },
          }],
        }, body.stream === true);
      if (text.includes("Original evidence (JSON):\n")) {
        assert.equal(body.tools?.length ?? 0, 0);
        const data = JSON.parse(
          text.split("Original evidence (JSON):\n").at(-1)!.split("\n")[0],
        );
        const left = data.left.originals[0], right = data.right.originals[0];
        assert.deepEqual([left.quote, right.quote].sort(), [...reports].sort());
        if (text.includes("independent L2 relationship reviewer")) {
          calls.review++;
          assert.match(data.proposal_hash, /^[0-9a-f]{64}$/);
          assert.equal(data.proposal.kind, "contradicts");
          await releaseReview.promise;
          return json({ decision: "accept", reason: "conflicting" });
        }
        if (text.includes("L1 relationship proposer")) {
          calls.l1++;
          return json({ decision: "defer", reason: "complex" });
        }
        assert(text.includes("L2 relationship proposer"));
        calls.l2++;
        return json({
          decision: "link",
          kind: "contradicts",
          basis: "inferred",
          direction: "left_to_right",
          reason: "conflicting",
          left_reference: left.reference,
          left_quote: left.quote,
          right_reference: right.reference,
          right_quote: right.quote,
        });
      }
      if (text.includes("Independent knowledge review (JSON):\n")) {
        calls.knowledge++;
        assert.equal(body.tools?.length ?? 0, 0);
        const data = JSON.parse(
          text.split("Independent knowledge review (JSON):\n").at(-1)!.split(
            "\n",
          )[0],
        );
        assert.equal(
          data.originals[0].text,
          "Mira recorded a sapphire test card.",
        );
        assert.equal(data.review.proposal[0].quote, data.originals[0].text);
        return json({ decision: "accept" });
      }
      if (text.includes(ordinary)) {
        assert(
          !text.includes(question) && !reports.some((r) => text.includes(r)),
        );
        calls.ordinary++;
        return content("Seven.");
      }
      assert(text.includes(question));
      calls.chat++;
      assert(
        body.tools.some((t: { function: { name: string } }) =>
          t.function.name === "moon_links"
        ),
      );
      const receipts = messages.filter((m) => m.role === "tool").map((m) =>
        JSON.parse(textOf(m.content))
      );
      if (!receipts.length) {
        assert(
          !reports.some((r) => text.includes(r)),
        );
        return tool("moon_search", { query: "north observatory mirrors" });
      }
      if (receipts.length === 1) {
        const records = receipts[0].records;
        assert.equal(records.length, 2);
        return tool("moon_links", { reference: records[0].reference });
      }
      assert.equal(receipts.length, 2);
      const [edge] = receipts[1].links;
      assert.equal(edge.disposition, "unresolved");
      assert.equal(edge.basis, "inferred");
      assert.equal(edge.kind, "contradicts");
      assert.deepEqual(
        edge.citations.map((c: { quote: string }) => c.quote).sort(),
        [...reports].sort(),
      );
      return content(
        "Inferred connection. The accounts are in unresolved disagreement. " +
          edge.citations.map((c: { quote: string; reference: string }) =>
            c.quote + " [" + c.reference + "]"
          ).join(" "),
      );
    } catch (error) {
      diagnostic = String(error);
      return new Response(null, { status: 422 });
    }
  },
);
async function cli(args: string[], input?: string) {
  const child = new Deno.Command(binary, {
    args: [
      "--home",
      home,
      "--database",
      database,
      "--dimensions",
      "64",
      "--json",
      ...args,
    ],
    clearEnv: true,
    cwd: root,
    stdin: "piped",
    stdout: "piped",
    stderr: "null",
  }).spawn();
  const writer = child.stdin.getWriter();
  if (input) await writer.write(new TextEncoder().encode(input));
  await writer.close();
  const r = await child.output();
  assert(r.success, "Fixture Moon command failed: " + args[0]);
  return JSON.parse(new TextDecoder().decode(r.stdout));
}
function state() {
  const db = new DatabaseSync(database, { readOnly: true });
  try {
    return {
      pairs: db.prepare("SELECT state FROM relationship_jobs").all().map((j) =>
        j.state
      ),
      attempts: db.prepare("SELECT status FROM knowledge_review_attempts").all()
        .map((j) => j.status),
    };
  } finally {
    db.close();
  }
}
async function waitFor(test: () => Promise<boolean>, name: string) {
  const deadline = Date.now() + 40000;
  while (Date.now() < deadline) {
    if (await test()) return;
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(
    "Timed out waiting for " + name + " " +
      JSON.stringify({ calls, state: state(), diagnostic }),
  );
}
const start = (name: string) =>
  startVaultGateway({
    root: join(root, name),
    node,
    launcher,
    config: {
      gateway: { http: { endpoints: { chatCompletions: { enabled: true } } } },
      agents: {
        defaults: {
          model: { primary: "fixture/" + model, fallbacks: [] },
          memorySearch: { enabled: false },
        },
      },
      tools: { profile: "messaging" },
      models: fixtureModels(
        "http://127.0.0.1:" + fixture.addr.port + "/v1",
        model,
      ),
      plugins: {
        allow: ["openai", "moon"],
        load: { paths: [resolve("assets/openclaw-plugin")] },
        slots: { contextEngine: "legacy", memory: "none" },
        entries: {
          moon: {
            enabled: true,
            config: {
              moonPath: binary,
              moonHome: home,
              dimensions: 64,
              mode: "lexical",
              learningEnabled: true,
              embeddingEnabled: false,
              learningTimeoutMs: 8000,
            },
          },
        },
      },
    },
  });
let gateway: Awaited<ReturnType<typeof start>> | undefined;
try {
  await cli(["init"]);
  const refs: string[] = [];
  for (const wording of reports) {
    await cli(
      ["privacy", "publish", "--actor", owner, "--kind", "fact"],
      wording,
    );
    const query = wording.split(" ")[0];
    refs.push((await cli(["vault", "search"], query)).records[0].reference);
  }
  const external = "Mira recorded a sapphire test card.";
  await cli(
    ["source", "import", "--scope", "fixture", "--allow-learning"],
    JSON.stringify({
      schema_version: 1,
      source_key: "card",
      kind: "external_document",
      content: external,
    }),
  );
  const proposed = await cli([
    "source",
    "learning",
    "prepare",
    "--scope",
    "fixture",
  ]);
  await cli([
    "source",
    "learning",
    "submit",
    "--scope",
    "fixture",
    "--job-id",
    proposed.job_id,
    "--lease-token",
    proposed.lease_token,
    "--allow-model-review",
  ], JSON.stringify({ schema_version: 1, claims: [{ quote: external }] }));
  const config = (time: string, enabled: boolean) =>
    Deno.writeTextFile(
      join(home, "moon.toml"),
      '[learning.l1]\nmodel="fixture/' + model +
        '"\nfallback_enabled=false\n[learning.l2]\nenabled=' + enabled +
        '\nmodel="fixture/' + model +
        '"\nfallback_enabled=false\ntimezone="UTC"\ndaily_at="' + time + '"\n',
    );
  await config("00:00", false);
  gateway = await start("l1");
  await waitFor(
    () => Promise.resolve(calls.l1 === 1 && state().pairs.includes("l2")),
    "committed L1 deferral",
  );
  await gateway.stop();
  gateway = undefined;
  assert.deepEqual(
    (await cli(["vault", "links", "--reference", refs[0]])).links,
    [],
  );
  // Exercise a real local clock boundary without editing any queue timestamps.
  const cutoff = (Math.floor(Date.now() / 60000) + 1) * 60000;
  await config(new Date(cutoff).toISOString().slice(11, 16), true);
  await new Promise((resolve) => setTimeout(resolve, cutoff - Date.now() + 25));
  gateway = await start("nightly");
  await waitFor(
    () => Promise.resolve(calls.review === 1),
    "independent relationship reviewer",
  );
  const ordinaryAnswer = await postVaultGateway(
    gateway,
    "/v1/chat/completions",
    {
      model: "openclaw",
      messages: [{ role: "user", content: ordinary }],
    },
    () => diagnostic,
  );
  assert.equal(ordinaryAnswer.choices[0].message.content, "Seven.");
  assert.deepEqual(
    (await cli(["vault", "links", "--reference", refs[0]])).links,
    [],
  );
  releaseReview.resolve();
  await waitFor(
    async () =>
      state().attempts.includes("accepted") &&
      (await cli(["vault", "links", "--reference", refs[0]])).links.length ===
        1,
    "nightly review: " + diagnostic,
  );
  const links = await Promise.all(
    refs.map((ref) => cli(["vault", "links", "--reference", ref])),
  );
  assert.deepEqual(links.map((p) => p.links[0].direction).sort(), [
    "backlink",
    "outgoing",
  ]);
  assert.equal(links[0].links[0].reference, refs[1]);
  const answer = await postVaultGateway(gateway, "/v1/chat/completions", {
    model: "openclaw",
    messages: [{ role: "user", content: question }],
  }, () => diagnostic);
  const reply = answer.choices[0].message.content;
  for (
    const expected of [
      "Inferred connection",
      "unresolved disagreement",
      ...reports,
      ...refs,
    ]
  ) assert(reply.includes(expected));
  assert.deepEqual(calls, {
    l1: 1,
    l2: 1,
    review: 1,
    knowledge: 1,
    ordinary: 1,
    chat: 3,
  });
  console.log(
    JSON.stringify({
      host: gateway.version,
      context_engine: "legacy",
      calls,
      stored_links: 1,
      directions: ["outgoing", "backlink"],
      labelled_answer: true,
      both_originals_cited: true,
    }),
  );
} finally {
  releaseReview.resolve();
  await gateway?.stop();
  await fixture.shutdown();
  await Deno.remove(root, { recursive: true });
}
