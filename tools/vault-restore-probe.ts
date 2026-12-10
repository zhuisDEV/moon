// Rehearse an actual pre-vault release, its backup, the forward migration and
// an offline audit. Only the supplied executables and new temporary homes run.
import assert from "node:assert/strict";
import { isAbsolute, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { createHash } from "node:crypto";

const [release, candidate] = Deno.args;
assert(release && candidate && isAbsolute(release) && isAbsolute(candidate));
const root = await Deno.makeTempDir({ prefix: "moon-vault-restore-" });
const original = join(root, "original"),
  next = join(root, "upgrade"),
  restored = join(root, "restored");
const db = (home: string) => join(home, "state", "moon.sqlite");
const owner = "discord:10000000000000001";
async function cli(bin: string, home: string, args: string[], input = "") {
  const child = new Deno.Command(bin, {
    args: ["--home", home, "--json", ...args],
    cwd: home,
    clearEnv: true,
    stdin: "piped",
    stdout: "piped",
    stderr: "null",
  }).spawn();
  const writer = child.stdin.getWriter();
  await writer.write(new TextEncoder().encode(input));
  await writer.close();
  const result = await child.output();
  assert(result.success, "fixture failed at " + args.slice(0, 2).join(" "));
  return JSON.parse(new TextDecoder().decode(result.stdout));
}
function inspect(home: string) {
  const dbh = new DatabaseSync(db(home), { readOnly: true });
  try {
    return {
      jobs: dbh.prepare(
        "SELECT job_id,revision_id,status FROM source_learning_jobs ORDER BY job_id",
      ).all(),
      owner: dbh.prepare("SELECT owner,scope FROM legacy_collection_owner")
        .get(),
      legacy: dbh.prepare(
        "SELECT document_id FROM privacy_legacy_documents ORDER BY 1",
      ).all(),
      public: dbh.prepare(
        "SELECT d.source_uri,d.body FROM memory_publications p JOIN documents d ON d.id=p.document_id",
      ).all(),
    };
  } finally {
    dbh.close();
  }
}
try {
  for (const home of [original, next, restored]) {
    await Deno.mkdir(join(home, "state"), { recursive: true, mode: 0o700 });
  }
  const ver = await cli(release, original, ["--version"]);
  assert.equal(ver.version, "2.9.5");
  assert.equal(ver.git_dirty, false);
  assert.equal(ver.git_commit, "10e13d4de85be1eb0823f290b62341cb7136aea0");
  await cli(release, original, ["init"]);
  await cli(
    release,
    original,
    ["privacy", "publish", "--actor", owner, "--kind", "fact"],
    "The archive daylight gauge is violet.",
  );
  await cli(release, original, [
    "remember",
    "--scope",
    "global",
    "--content",
    "The historic logbook is green.",
  ]);
  // Model a global record frozen during migration 15. Modern global writes
  // are deliberately never added to that legacy ownership set by Moon itself.
  const seed = new DatabaseSync(db(original));
  try {
    assert.equal(
      Number(
        seed.prepare(
          "INSERT INTO privacy_legacy_documents SELECT id FROM documents WHERE scope='global' AND source_kind='memory'",
        ).run().changes,
      ),
      1,
    );
  } finally {
    seed.close();
  }
  await cli(release, original, ["privacy", "assign-legacy", "--owner", owner]);
  await cli(
    release,
    original,
    ["source", "import", "--scope", "observatory", "--allow-learning"],
    JSON.stringify({
      schema_version: 1,
      source_key: "roof",
      kind: "external_document",
      content: "The observatory roof is checked before opening.",
    }),
  );
  const baseline = inspect(original);
  assert.equal(baseline.jobs.length, 1);
  assert.equal(baseline.jobs[0].status, "queued");
  assert.equal(baseline.legacy.length, 1);
  const backup = join(root, "schema-21.sqlite");
  await cli(release, original, ["backup", "--destination", backup]);
  const digest = async () =>
    createHash("sha256").update(await Deno.readFile(backup)).digest("hex");
  const before = await digest();
  await Deno.copyFile(backup, db(next));
  await cli(candidate, next, ["init"]);
  const modern = await cli(candidate, next, ["health"]);
  assert(modern.ok);
  assert.equal(modern.schema_version, 25);
  assert.deepEqual(inspect(next), baseline);
  const hit =
    (await cli(candidate, next, ["vault", "search"], "archive daylight"))
      .records[0];
  assert.equal(
    (await cli(candidate, next, [
      "vault",
      "read",
      "--reference",
      hit.reference,
    ])).record.text,
    baseline.public[0].body,
  );
  assert.equal(
    (await cli(candidate, next, ["vault", "search"], "historic logbook"))
      .records.length,
    0,
  );
  const bundle = join(root, "owner.tar.gz");
  await cli(candidate, next, [
    "vault",
    "audit-export",
    "--scope",
    String(baseline.owner?.scope),
    "--output",
    bundle,
  ]);
  const report = await cli(candidate, next, [
    "vault",
    "audit-verify",
    "--scope",
    String(baseline.owner?.scope),
    "--bundle",
    bundle,
  ]);
  assert.equal(report.record_counts.legacy_memory, 1);
  await Deno.copyFile(backup, db(restored));
  const oldHealth = await cli(release, restored, ["health"]);
  assert(oldHealth.ok);
  assert.equal(oldHealth.schema_version, 21);
  assert.deepEqual(inspect(restored), baseline);
  assert.equal(await digest(), before);
  console.log(
    JSON.stringify({
      release: ver.version,
      upgraded_schema: modern.schema_version,
      restored_schema: oldHealth.schema_version,
      backup_unchanged: true,
      exact_public_read: true,
      preserved_legacy_owner: true,
      legacy_absent_from_public: true,
      preserved_queued_job: true,
      offline_owner_audit: true,
    }),
  );
} finally {
  await Deno.remove(root, { recursive: true });
}
