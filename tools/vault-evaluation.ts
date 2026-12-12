// Shared isolation boundary for synthetic development evaluations.
import assert from "node:assert/strict";
import { join } from "node:path";
const encoder = new TextEncoder();
export const settings = {
  learningMaxMemories: 3,
  learningMinConfidence: 0.78,
  learningMinImportance: 0.55,
  observationTtlHours: 24,
};
export function blindRequests(tasks: { prompt: string }[]) {
  return tasks.map(({ prompt }) => ({ task_id: crypto.randomUUID(), prompt }))
    .sort((a, b) => a.task_id.localeCompare(b.task_id));
}

export function times(samples: number[]) {
  const sorted = [...samples].sort((a, b) => a - b);
  return {
    count: sorted.length,
    totalMs: Math.round(sorted.reduce((s, x) => s + x, 0)),
    p50Ms: Math.round(sorted[Math.ceil(sorted.length * .5) - 1] ?? 0),
    p95Ms: Math.round(sorted[Math.ceil(sorted.length * .95) - 1] ?? 0),
  };
}

export async function runFixture(
  root: string,
  program: string,
  args: string[],
  input: string,
) {
  const child = new Deno.Command(program, {
    cwd: root,
    args,
    clearEnv: true,
    stdin: "piped",
    stdout: "piped",
    stderr: "null",
    signal: AbortSignal.timeout(150000),
  }).spawn();
  const writer = child.stdin.getWriter();
  await writer.write(encoder.encode(input));
  await writer.close();
  const r = await child.output();
  if (!r.success || r.stdout.length > 131072) {
    throw Error("Isolated command failed or exceeded the output budget");
  }
  return new TextDecoder().decode(r.stdout).trim();
}

export async function exchange(
  path: string,
  round: number,
  requests: ReturnType<typeof blindRequests>,
): Promise<Record<string, unknown>> {
  const now = performance.now();
  const file = join(path, "responses-" + round + ".json");
  await Deno.writeTextFile(
    join(path, "requests-" + round + ".json"),
    JSON.stringify(requests),
    { createNew: true, mode: 0o600 },
  );
  console.error("Awaiting blind batch", round, requests.length);
  for (;;) {
    try {
      await Deno.stat(file);
      break;
    } catch (e) {
      if (!(e instanceof Deno.errors.NotFound)) throw e;
    }
    if (performance.now() - now > 1200000) {
      throw Error("Blind batch timed out");
    }
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  const replies = JSON.parse(await Deno.readTextFile(file));
  assert(
    Object.keys(replies).length === requests.length &&
      requests.every((r) => Object.hasOwn(replies, r.task_id)),
    "Response ids do not match requests",
  );

  return replies;
}
