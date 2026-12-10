// The host probes share one small corpus. All facts are synthetic.
export const PUBLIC_QUERY = "lighthouse calibration marker";
export const PUBLIC_MARKER = "Amber Kestrel";
export const PUBLIC_TEXT =
  `The lighthouse calibration marker is ${PUBLIC_MARKER}.`;
export const PRIVATE_QUERY = "greenhouse specimen label";
export const PRIVATE_MARKER = "Silver Finch";
export const PRIVATE_TEXT =
  `The greenhouse specimen label is ${PRIVATE_MARKER}.`;
export const WITHDRAWN_QUERY = "archived sundial engraving";
export const WITHDRAWN_MARKER = "Cobalt Wren";
export const PRIVATE_OWNER = "discord:100000000000000001";

export async function seedVaultCorpus(
  moonBinary: string,
  moonHome: string,
  publicText = PUBLIC_TEXT,
) {
  const state = moonHome + "/state";
  const database = state + "/moon.sqlite";
  await Deno.mkdir(state, { recursive: true, mode: 0o700 });
  // Reserve a new file before the first writable Moon command. An accidental
  // rerun against an existing database must fail before it can migrate it.
  (await Deno.open(database, { createNew: true, write: true, mode: 0o600 }))
    .close();

  async function moon<T>(args: string[], input = ""): Promise<T> {
    const child = new Deno.Command(moonBinary, {
      args: ["--home", moonHome, "--database", database, "--json", ...args],
      cwd: moonHome,
      clearEnv: true,
      stdin: "piped",
      stdout: "piped",
      stderr: "null",
    }).spawn();
    const writer = child.stdin.getWriter();
    await writer.write(new TextEncoder().encode(input));
    await writer.close();
    const result = await child.output();
    if (!result.success) {
      throw new Error(
        `Corpus fixture failed at ${args[0]} (exit ${result.code})`,
      );
    }
    return JSON.parse(new TextDecoder().decode(result.stdout));
  }

  const publishArgs = [
    "privacy",
    "publish",
    "--actor",
    PRIVATE_OWNER,
    "--kind",
    "fact",
  ];
  const publicFact = await moon<{ document_id: number }>(
    publishArgs,
    publicText,
  );
  const retired = await moon<{ document_id: number }>(
    publishArgs,
    `The archived sundial engraving was ${WITHDRAWN_MARKER}.`,
  );
  const admission = "1".padStart(64, "0");
  const owner = JSON.stringify([PRIVATE_OWNER]);
  const session = "vault-probe-synthetic-turn";
  await moon([
    "privacy",
    "bind-room",
    "--sender",
    PRIVATE_OWNER,
    "--admission-key",
    admission,
    "--audience-json",
    owner,
    "--owners-json",
    owner,
  ]);
  const evidence = await moon<{ scope: string }>([
    "record",
    "--session-id",
    session,
    "--admission-key",
    admission,
  ], "User:\n" + PRIVATE_TEXT);
  const privateFact = await moon<{ document_id: number }>([
    "distill",
    "--scope",
    evidence.scope,
    "--key",
    "greenhouse:specimen",
    "--session-id",
    session,
    "--evidence-quote",
    PRIVATE_TEXT,
  ], PRIVATE_TEXT);

  async function check(query: string, readers: string[], expected: number[]) {
    const packet = await moon<{ candidates: { document_id: number }[] }>([
      "recall-candidates",
      "--audience-json",
      JSON.stringify(readers),
      "--mode",
      "lexical",
    ], JSON.stringify([{ text: query, temporal: false }]));
    const ids = packet.candidates.map((record) => record.document_id);
    if (
      ids.length !== expected.length || expected.some((id) => !ids.includes(id))
    ) {
      throw new Error(
        `Fixture recall mismatch for "${query}" with ${readers.length} readers`,
      );
    }
  }
  await check(PUBLIC_QUERY, [], [publicFact.document_id]);
  await check(PRIVATE_QUERY, [PRIVATE_OWNER], [privateFact.document_id]);
  await check(PRIVATE_QUERY, [], []);
  await check(PRIVATE_QUERY, [PRIVATE_OWNER, "discord:100000000000000002"], []);
  await check(WITHDRAWN_QUERY, [], [retired.document_id]);
  await moon([
    "privacy",
    "withdraw",
    "--actor",
    PRIVATE_OWNER,
    "--id",
    String(retired.document_id),
  ]);
  await check(WITHDRAWN_QUERY, [], []);
  // The operator path is used only by the fixture oracle to construct known
  // public and forbidden references. These URIs never enter agent prompts.
  async function sourceUri(query: string, documentId: number) {
    const hits = await moon<{ document_id: number; source_uri: string }[]>([
      "search",
      "--query",
      query,
      "--mode",
      "lexical",
      "--kind",
      "memory",
    ]);
    const match = hits.find((hit) => hit.document_id === documentId);
    if (!match) throw new Error("Fixture source URI unavailable");
    return match.source_uri;
  }
  return {
    moon,
    publicDocumentId: publicFact.document_id,
    publicUri: () => sourceUri(PUBLIC_QUERY, publicFact.document_id),
    privateUri: () => sourceUri(PRIVATE_QUERY, privateFact.document_id),
    withdrawPublic: () =>
      moon([
        "privacy",
        "withdraw",
        "--actor",
        PRIVATE_OWNER,
        "--id",
        String(publicFact.document_id),
      ]),
  };
}
