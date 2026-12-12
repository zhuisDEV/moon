import assert from "node:assert/strict";
import { exactFact } from "./vault-judgement-oracle.ts";
import { corrections } from "./vault-judgement-cases.ts";
import { blindRequests } from "./vault-evaluation.ts";
import { score, selectCases } from "./vault-judgement.ts";

function results(smoke = false) {
  return selectCases(smoke).map((example) => ({
    example,
    nominated: true,
    linked: "related" in example && example.related,
    foundHead: true,
    corrected: "expected" in example,
    preserved: true,
    added: true,
    authorised: true,
    leaks: 0,
  }));
}

Deno.test("the bilingual benchmark keeps its positive, decoy and correction denominators", () => {
  const rows = results();
  const tally = score(rows);
  assert.equal(tally.cases, 150);
  assert.equal(tally.positive, 40);
  assert.equal(tally.negative, 50);
  assert.equal(tally.updates, 30);
  assert.equal(tally.controls, 30);
  assert.equal(tally.denialChecks, 450);
  assert.equal(new Set(rows.map((r) => r.example.id)).size, 150);
  const utterances = rows.flatMap(({ example: e }) =>
    "left" in e ? [e.left, e.right] : [e.previous, e.update]
  );
  assert.equal(new Set(utterances).size, 300);
  for (const u of utterances) {
    assert(u.trim() && new TextEncoder().encode(u).length <= 512);
  }
  for (const language of ["en", "zh", "mixed"]) {
    const group = score(rows.filter((r) => r.example.language === language));
    assert(
      group.positive && group.negative && group.updates &&
        group.controls === 10,
    );
  }
  const quick = score(results(true));
  assert.deepEqual([quick.positive, quick.negative, quick.updates], [8, 10, 6]);
});

Deno.test("unpublished positives, stale updates and unauthorised hits count against qualification", () => {
  const rows = results();
  const positive = rows.filter((r) => r.linked),
    negative = rows.filter((r) => "related" in r.example && !r.linked),
    updates = rows.filter((r) => r.corrected);
  for (const row of positive.slice(0, 4)) row.linked = false;
  negative[0].linked = true;
  updates[0].corrected = false;
  assert(score(rows).meetsTargets);
  for (const row of [positive[4], negative[1]]) {
    row.linked = !row.linked;
    assert(!score(rows).meetsTargets);
    row.linked = !row.linked;
  }
  updates[1].corrected = false;
  assert(!score(rows).meetsTargets);
  updates[1].corrected = true;
  assert(
    !score([{ ...rows[0], invalid: true }, ...rows.slice(1)]).meetsTargets,
  );
  rows[0].leaks = 1;
  assert(!score(rows).meetsTargets);
  rows[0].leaks = 0;
  rows[0].authorised = false;
  assert(!score(rows).meetsTargets);
  rows[0].authorised = true;
  rows.at(-1)!.preserved = false;
  assert(!score(rows).meetsTargets);
});

Deno.test("only opaque task ids and prompts cross the exchange boundary", () => {
  const internal = [{
    prompt: "first",
    expected: "secret",
    session_id: "fixture",
    lease_token: "private",
  }, { prompt: "second", related: false }];
  const requests = blindRequests(internal);
  assert.deepEqual(requests.map((r) => r.prompt).sort(), ["first", "second"]);
  for (const request of requests) {
    assert.deepEqual(Object.keys(request).sort(), ["prompt", "task_id"]);
  }
  const ids = new Set(
    [...requests, ...blindRequests(internal)].map((r) => r.task_id),
  );
  assert.equal(ids.size, 4);
});

Deno.test("exact factual updates preserve quantities, tense and the whole asserted claim", () => {
  for (const update of corrections) {
    assert(exactFact(update, update.update));
    assert(!exactFact(update, update.previous));
    assert(!exactFact(update, update.expected));
    assert(
      !exactFact(
        update,
        update.update.replace(update.expected, update.expected + "0"),
      ),
    );
    assert(!exactFact(update, "Not true: " + update.update));
  }
  const labelled = corrections.find((e) => e.id === "j104")!;
  assert(exactFact(labelled, "溪岸小剧场的观众席有 68 个座位。"));
  assert(!exactFact(labelled, "溪岸小剧场的观众席有 680 个座位。"));
  assert(!exactFact(labelled, "观众席有 68 个座位。"));
});
