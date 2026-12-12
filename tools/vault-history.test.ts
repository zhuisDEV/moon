import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { stories } from "./vault-history-cases.ts";
import { guest, owner } from "./vault-history-worker.ts";
import {
  canRead,
  recallResult,
  replayAnswers,
  stream,
} from "./vault-history.ts";

Deno.test("a shared history separates multilingual updates, lookalikes and speakers", () => {
  const waves = stream(), events = waves.flat();
  assert.deepEqual(waves.map((w) => w.length), [60, 60, 24]);
  assert.equal(new Set(events.map((e) => e.text)).size, 144);
  assert.equal(new Set(stories.map((s) => s.query)).size, 24);
  for (const language of ["en", "zh", "mixed"]) {
    assert.equal(stories.filter((s) => s.language === language).length, 8);
  }
  for (const [i, s] of stories.entries()) {
    const group = events.filter((e) => e.story === i);
    assert.deepEqual(group.map((e) => e.kind).sort(), [
      "control",
      "decoy",
      "first",
      "second",
      "skip",
      "update",
    ]);
    const first = group.find((e) => e.kind === "first")!;
    const contrast = group.find((e) => e.kind === "control")!;
    const update = group.find((e) => e.kind === "update")!;
    assert(update.at - first.at > 16 * 86400000);
    assert(
      contrast.text.includes(s.query) && first.text.includes(s.query) &&
        update.text.includes(s.query),
    );
    assert(!s.second.includes(s.query) && !s.decoy.includes(s.query));
    assert(
      first.text.includes(s.obsolete) && update.text.includes(s.current) &&
        !update.text.includes(s.obsolete),
    );
    assert.deepEqual(first.readers, [owner]);
    assert.deepEqual(contrast.readers, i % 2 === 0 ? [guest] : [owner, guest]);
  }
});
Deno.test("a visible link between two direct hits cannot inflate graph recall", () => {
  const anchor = { document_id: 1, matched_queries: [0] };
  const peer = { document_id: 2, matched_queries: [], via: { anchor_id: 1 } };
  assert.deepEqual(recallResult([anchor, peer], 1, 2), {
    direct: true,
    linked: true,
  });
  assert(!recallResult([peer], 1, 2).linked);
  assert(!recallResult([anchor, peer], 1, 3).linked);
  assert(
    !recallResult([anchor, { ...peer, matched_queries: [0] }], 1, 2).linked,
  );
  assert(
    !recallResult([anchor, { ...peer, via: { anchor_id: 7 } }], 1, 2).linked,
  );
});
Deno.test("the history oracle checks every listener and rejects missing authority", () => {
  assert(canRead([owner, guest], [guest]));
  assert(canRead([owner, guest], [guest, owner]));
  assert(!canRead([owner, guest], []));
  assert(!canRead([owner], [owner, guest]));
  assert(!canRead([owner, guest], [guest, "visitor"]));
});
Deno.test("replay consumes only byte-identical prompts, once each", () => {
  const prompt = "海棠架第 50 层。";
  const rows = new Map([[createHash("sha256").update(prompt).digest("hex"), {
    decision: "none",
  }]]);
  assert.throws(
    () => replayAnswers(rows, [{ prompt: prompt + " " }]),
    /Unseen prompt/,
  );
  assert.equal(
    replayAnswers(rows, [{ prompt }]).get(prompt),
    '{"decision":"none"}',
  );
  assert.throws(() => replayAnswers(rows, [{ prompt }]), /Unseen prompt/);
});
