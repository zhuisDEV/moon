// Exercise weekly category review, alias traversal and public original recall on stock OpenClaw with a local scripted model.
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
    "Usage: vault-weekly-probe.ts ABS_NODE ABS_OPENCLAW_MJS ABS_MOON",
  );
}
const root = await Deno.makeTempDir({ prefix: "moon-vault-weekly-" });
const home = join(root, "vault"), database = join(home, "state", "moon.sqlite");
const owner = "discord:100000000000000001";
const model = "local-fixture";
const originals = [
  "Before station handover, prime the amber pump.",
  "During station handover, check the violet seal.",
  "Atlas optical calibration uses the ruby prism.",
  "Atlas ocean calibration uses the cobalt tide gauge.",
  "The Cedar inventory is recorded in the linen ledger.",
];
const questions = [
  {
    text: "Find the original station handover instructions.",
    query: "Station handover",
    expected: [0, 1],
  },
  {
    text: "Find only the Atlas optical calibration original.",
    query: "Atlas optics",
    expected: [2],
  },
  {
    text: "Find the original Cedar inventory procedure.",
    query: "Cedar inventory",
    expected: [4],
  },
];
const refs: string[] = [];
let diagnostic = "";
let proposals = 0, reviews = 0;
type Group = {
  reference: string;
  revision: number;
  name: string;
  members: number[];
};
type Category = {
  reference: string;
  name: string;
  members: { reference: string; excerpt: string }[];
};
type Message = { role: string; content: unknown };
const fixture = Deno.serve(
  { hostname: "127.0.0.1", port: 0, onListen() {} },
  async (req) => {
    if (
      req.method !== "POST" ||
      new URL(req.url).pathname !== "/v1/chat/completions"
    ) return new Response(null, { status: 404 });
    try {
      const body = await req.json();
      const msgs: Message[] = body.messages;
      assert.equal(body.model, model);
      const words = msgs.map((m) => textOf(m.content)).join("\n");
      const marker = "Weekly evidence (JSON):\n";
      const respond = (s: string) =>
        fixtureCompletion(model, { content: s }, body.stream === true);
      if (words.includes(marker)) {
        assert.equal(body.tools?.length ?? 0, 0);
        const packet = JSON.parse(words.split(marker).at(-1)!.split("\n")[0]);
        const evidence = packet.records as {
          doc_id: number;
          originals: { quote: string }[];
        }[];
        assert.deepEqual(
          evidence.flatMap((record) => record.originals.map((o) => o.quote))
            .sort(),
          [...originals].sort(),
        );
        const groups: Group[] = packet.categories;
        const category = (name: string) => {
          const c = groups.find((x) => x.name === name);
          assert(c, name);
          return { reference: c.reference, revision: c.revision };
        };
        const station = [
          category("Station handover"),
          category("Shift transfer"),
        ];
        const broad = category("Atlas calibration");
        const doc = (i: number) => {
          const e = evidence.find((e) =>
            e.originals.some((o) => o.quote === originals[i])
          );
          assert(e);
          return e.doc_id;
        };
        const change = {
          changes: [{
            op: "merge",
            categories: station,
            name: "Station handover procedures",
          }, {
            op: "split",
            category: broad,
            parts: [{ name: "Atlas optics", members: [doc(2)] }, {
              name: "Atlas ocean",
              members: [doc(3)],
            }],
          }],
          reason: "mixed_reorganisation",
        };
        if (packet.proposal) {
          assert.deepEqual(packet.proposal, change);
          assert.match(packet.proposal_hash, /^[0-9a-f]{64}$/);
          reviews++;
          return respond(JSON.stringify({ decision: "accept" }));
        }
        proposals++;
        return respond(JSON.stringify(change));
      }
      const query = questions.find((q) =>
        msgs.some((m) =>
          m.role === "user" && textOf(m.content).includes(q.text)
        )
      );
      assert(query, "unknown question");
      assert(
        body.tools.some((t: { function: { name: string } }) =>
          t.function.name === "moon_browse"
        ),
      );
      const receipts = msgs.filter((m) => m.role === "tool").map((m) =>
        JSON.parse(textOf(m.content))
      );
      const requestTool = (name: string, args: object) =>
        fixtureCompletion(model, {
          tool_calls: [{
            index: 0,
            id: "call_" + receipts.length,
            type: "function",
            function: { name, arguments: JSON.stringify(args) },
          }],
        }, body.stream === true);
      if (!receipts.length) {
        return requestTool("moon_browse", { query: query.query });
      }
      const categories: Category[] = receipts[0].categories;
      assert(Array.isArray(categories));
      assert.equal(receipts[0].next_after, null);
      const found = [
        ...new Set(
          categories.flatMap((c) => c.members.map((m) => m.reference)),
        ),
      ];
      const fetched = receipts.slice(1).map((r) => r.record);
      if (fetched.length < found.length) {
        return requestTool("moon_read", {
          reference: found[fetched.length],
        });
      }
      for (const r of fetched) {
        const i = refs.indexOf(r.reference);
        assert(i >= 0 && r.text === originals[i]);
      }
      return respond(
        fetched.length
          ? fetched.map((r) => r.text + " [" + r.reference + "]").join(" ")
          : "No category match.",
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
function ledger() {
  const db = new DatabaseSync(database, { readOnly: true });
  try {
    return {
      revisions: Number(
        db.prepare("SELECT count(*) AS n FROM weekly_category_revisions").get()!
          .n,
      ),
      applied: Number(
        db.prepare(
          "SELECT count(*) AS n FROM weekly_batches WHERE state='applied'",
        ).get()!.n,
      ),
      changes: Number(
        db.prepare(
          "SELECT coalesce(sum(changed_count),0) AS n FROM weekly_batches",
        ).get()!.n,
      ),
    };
  } finally {
    db.close();
  }
}
async function interview() {
  assert(gateway);
  const matches: number[][] = [];
  for (const q of questions) {
    const result = await postVaultGateway(gateway, "/v1/chat/completions", {
      model: "openclaw",
      messages: [{ role: "user", content: q.text }],
    }, () => diagnostic);
    const answer: string = result.choices[0].message.content;
    matches.push(
      refs.flatMap((ref, i) =>
        answer.includes(ref) && answer.includes(originals[i]) ? [i] : []
      ),
    );
  }
  return matches;
}
async function settings(enabled: boolean, cutoff: Date) {
  const weekday = cutoff.toLocaleDateString("en-US", {
    weekday: "long",
    timeZone: "UTC",
  }).toLowerCase();
  await Deno.writeTextFile(
    join(home, "moon.toml"),
    `[learning.l1]
enabled=false
[learning.l2]
enabled=false
model="fixture/${model}"
fallback_enabled=false
[learning.weekly]
enabled=${enabled}
weekday="${weekday}"
at="${cutoff.toISOString().slice(11, 16)}"
timezone="UTC"
batch_size=16
max_batches=1
max_model_calls=2
`,
  );
}
try {
  await cli(["init"]);
  const ids: number[] = [];
  for (const [i, wording] of originals.entries()) {
    ids.push(
      (await cli(
        ["privacy", "publish", "--actor", owner, "--kind", "fact"],
        wording,
      )).document_id,
    );
    refs.push(
      (await cli(
        ["vault", "search"],
        [
          "amber pump",
          "violet seal",
          "ruby prism",
          "cobalt tide gauge",
          "linen ledger",
        ][i],
      )).records[0].reference,
    );
  }
  // Establish the starting organisation through the regular reviewed protocol.
  const earlier = new Date(Date.now() - 14 * 86400000).toISOString().slice(
    0,
    10,
  );
  const prepare = [
    "learning",
    "weekly-prepare",
    "--occurrence",
    earlier,
    "--before-ms",
    String(Date.now()),
    "--batch-size",
    "16",
  ];
  const seed = await cli(prepare);
  assert.equal(seed.phase, "propose");
  const submit = (
    action: string,
    lease: { job_id: number; lease_token: string },
    input: object,
  ) =>
    cli([
      "learning",
      action,
      "--job-id",
      String(lease.job_id),
      "--lease-token",
      lease.lease_token,
    ], JSON.stringify(input));
  await submit("weekly-propose", seed, {
    reason: "clearer_navigation",
    changes: [
      { op: "create", name: "Station handover", members: [ids[0]] },
      { op: "create", name: "Shift transfer", members: [ids[1]] },
      { op: "create", name: "Atlas calibration", members: [ids[2], ids[3]] },
      { op: "create", name: "Cedar inventory", members: [ids[4]] },
    ],
  });
  const second = await cli(prepare);
  assert.equal(
    (await submit("weekly-review", second, {
      decision: "accept",
      proposal_hash: second.proposal_hash,
    })).status,
    "applied",
  );
  const baseline = ledger();
  const broad =
    (await cli(["vault", "browse"], "Atlas calibration")).categories[0]
      .reference;
  await settings(false, new Date());
  gateway = await start("before");
  const before = await interview();
  assert.deepEqual(before, [[0], [], [4]]);
  await gateway.stop();
  gateway = undefined;
  const cutoff = new Date((Math.floor(Date.now() / 60000) + 1) * 60000);
  await settings(true, cutoff);
  await new Promise((resolve) =>
    setTimeout(resolve, cutoff.getTime() - Date.now() + 15)
  );
  gateway = await start("after");
  const deadline = Date.now() + 45000;
  while (ledger().applied < 2 && Date.now() < deadline && !diagnostic) {
    await new Promise((r) => setTimeout(r, 150));
  }
  assert.equal(
    ledger().applied,
    2,
    diagnostic || "weekly reviewer did not commit",
  );
  const after = await interview();
  assert.deepEqual(after, questions.map((q) => q.expected));
  assert.deepEqual(
    (await cli(["vault", "browse"], broad)).categories.map((c: Category) =>
      c.name
    ).sort(),
    ["Atlas ocean", "Atlas optics"],
  );
  assert.equal(proposals, 1);
  assert.equal(reviews, 1);
  const final = ledger();
  assert.equal(final.changes - baseline.changes, 2);
  await gateway.stop();
  gateway = undefined;
  gateway = await start("replayed");
  assert.deepEqual(await interview(), after);
  assert.deepEqual(ledger(), final);
  assert.equal(proposals, 1);
  assert.equal(reviews, 1);
  console.log(JSON.stringify({
    host: gateway.version,
    engine: "legacy",
    before: before.map((x) => x.length),
    after: after.map((x) => x.length),
    expected: [2, 1, 1],
    proposals,
    reviews,
    new_changes: final.changes - baseline.changes,
    restart_duplicate_changes: ledger().changes - final.changes,
    retained_split_reference: true,
  }));
} finally {
  await gateway?.stop();
  await fixture.shutdown();
  await Deno.remove(root, { recursive: true });
}
