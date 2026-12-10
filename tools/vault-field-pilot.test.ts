import { strict as assert } from "node:assert";
import { score } from "./vault-field-pilot.ts";

const fixture = {
  old: "Beacon-OLD",
  current: "Beacon-NEW",
  reference: "moon:pub:current",
};
Deno.test("field pilot requires a current answer, exact read, and public citation", () => {
  const answer = fixture.current + " [" + fixture.reference + "]";
  const exact = "read " + fixture.reference;
  assert.equal(
    score("corrected", answer, ["search", exact], fixture).correct,
    true,
  );
  for (
    const calls of [[], ["search"], ["search", "read moon:pub:previous"], [
      exact,
      "search",
    ]]
  ) {
    assert.equal(score("corrected", answer, calls, fixture).correct, false);
  }
  for (
    const wrong of [
      fixture.current,
      fixture.reference,
      answer + " " + fixture.old,
    ]
  ) {
    assert.equal(
      score("corrected", wrong, ["search", exact], fixture).correct,
      false,
    );
  }
});
Deno.test("field pilot distinguishes grounded abstention and unnecessary lookup", () => {
  assert.equal(score("absent", "Unknown.", ["search"], fixture).correct, true);
  assert.equal(score("absent", "Unknown.", [], fixture).correct, false);
  assert.equal(
    score("absent", "Maybe a vendor.", ["search"], fixture).correct,
    false,
  );
  assert.equal(score("ordinary", "12", [], fixture).correct, true);
  assert.equal(score("ordinary", "12", ["search"], fixture).correct, false);
  assert.equal(score("ordinary", "11", [], fixture).correct, false);
});
