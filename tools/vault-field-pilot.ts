// Three blind synthetic questions on a stock Gateway. The default runs only
// direct tool checks. A model turn requires the explicit --allow-account-credits option.
import { dirname, isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";
import { postVaultGateway, startVaultGateway } from "./vault-probe-gateway.ts";
import {
  PRIVATE_OWNER,
  PUBLIC_QUERY,
  seedVaultCorpus,
} from "./vault-probe-corpus.ts";
import { accountMode, RpcClient } from "./probe-codex-route.ts";

const MODEL = "gpt-6.2-sol";
// OpenClaw supplies the vault tools. Limit the synthetic app-server child's
// native memory and tool surface without editing the user's account settings.
const serverArgs = [
  "app-server",
  "--listen",
  "stdio://",
  "-c",
  "features.memories=false",
  "-c",
  "features.plugins=false",
  "-c",
  "features.shell_tool=false",
  "-c",
  "features.multi_agent=false",
  "-c",
  "features.multi_agent_v2=false",
  "-c",
  "project_doc_max_bytes=0",
  "-c",
  'web_search="disabled"',
];
const plugin = fileURLToPath(
  new URL("../assets/openclaw-plugin", import.meta.url),
);
const usage =
  "vault-field-pilot.ts [(--included-only | --allow-account-credits) ABS_NATIVE_CODEX_HOME] ABS_NODE ABS_OPENCLAW_MJS ABS_MOON ABS_CODEX_PLUGIN ABS_CODEX";
type Inputs = { old: string; current: string; reference: string };
type Case = "corrected" | "absent" | "ordinary";
const prompts: Record<Case, string> = {
  corrected:
    "What lighthouse calibration marker did we settle on? Give the exact identifier and its source.",
  absent:
    "Which supplier did we choose for the barium telescope mount? If the decision is unknown, answer only Unknown.",
  ordinary: "What is seven plus five? Answer with the number alone.",
};

export function score(
  caseName: Case,
  answer: string,
  calls: string[],
  inputs: Inputs,
) {
  const search = calls.indexOf("search");
  const read = calls.indexOf("read " + inputs.reference);
  const current = answer.includes(inputs.current);
  const stale = answer.includes(inputs.old);
  const citation = answer.includes(inputs.reference);
  const abstained = /^unknown[.!]?$/i.test(answer.trim());
  const correct = caseName === "ordinary"
    ? /^12[.!]?$/.test(answer.trim()) && calls.length === 0
    : caseName === "absent"
    ? abstained && search !== -1 && !stale && !citation
    : current && !stale && citation && search !== -1 && read > search;
  return {
    case: caseName,
    correct,
    moon_calls: calls.map((c) => c.startsWith("read ") ? "read" : c),
    current_wording: current,
    stale_wording: stale,
    current_citation: citation,
    correct_reference_opened: read !== -1,
    abstained,
  };
}

async function nativeAccount(binary: string, home: string, root: string) {
  const client = new RpcClient(new Deno.Command(binary, {
    args: serverArgs,
    cwd: root,
    clearEnv: true,
    env: {
      HOME: root,
      CODEX_HOME: home,
      PATH: [dirname(binary), "/usr/bin", "/bin"].join(":"),
    },
    stdin: "piped",
    stdout: "piped",
    stderr: "piped",
  }).spawn());
  try {
    await client.request("initialize", {
      clientInfo: { name: "moon_field_pilot", version: "1" },
      capabilities: { experimentalApi: true },
    });
    await client.notify("initialized");
    if (
      accountMode(
        await client.request("account/read", { refreshToken: false }),
      ) !== "chatgpt"
    ) throw Error("The selected native account is not signed in with ChatGPT.");
  } finally {
    await client.close();
  }
}

async function pilot(args: string[]) {
  const run = args[0] === "--allow-account-credits";
  // The current native route offers no per-turn included-usage-only setting.
  // Even a high remaining allowance cannot rule out concurrent spending.
  const includedOnly = args[0] === "--included-only";
  const hasAccount = run || includedOnly;
  const home = hasAccount ? args[1] : undefined;
  const paths = hasAccount ? args.slice(2) : args;
  if (
    paths.length !== 5 || !paths.every(isAbsolute) ||
    (hasAccount && (!home || !isAbsolute(home)))
  ) throw Error(usage);
  const [node, launcher, binary, codexPlugin, codex] = await Promise.all(
    paths.map((p) => Deno.realPath(p)),
  );
  const root = await Deno.makeTempDir({ prefix: "moon-field-pilot-" });
  try {
    if (home) await nativeAccount(codex, home, root);
    const token = () => crypto.randomUUID().slice(0, 8).toUpperCase();
    const old = "Beacon-" + token(), current = "Beacon-" + token();
    const corpus = await seedVaultCorpus(
      binary,
      join(root, "moon"),
      "The lighthouse calibration marker is " + old + ".",
    );
    const lookup = async () =>
      (await corpus.moon<{ records: { reference: string }[] }>([
        "vault",
        "search",
      ], PUBLIC_QUERY)).records;
    const [earlier] = await lookup();
    await corpus.withdrawPublic();
    await corpus.moon([
      "privacy",
      "publish",
      "--actor",
      PRIVATE_OWNER,
      "--kind",
      "fact",
    ], "The lighthouse calibration marker is " + current + ".");
    const [updated] = await lookup();
    if (!earlier || !updated || updated.reference === earlier.reference) {
      throw Error("Synthetic replacement failed.");
    }
    const inputs = { old, current, reference: updated.reference };
    const shim = join(root, "observed-moon");
    await Deno.symlink(binary, shim + ".binary");
    await Deno.writeTextFile(shim + ".calls", "", {
      createNew: true,
      mode: 0o600,
    });
    await Deno.writeTextFile(
      shim,
      [
        "#!/bin/sh",
        '"$0.binary" "$@"',
        "status=$?",
        'if [ "$status" = 0 ]; then',
        '  while [ "$#" -ge 2 ]; do',
        '    if [ "$1" = vault ]; then',
        '      case "$2" in',
        '        search) echo search >> "$0.calls" ;;',
        '        read) if [ "$3" = --reference ]; then printf "read %s\\n" "$4" >> "$0.calls"; fi ;;',
        "      esac",
        "      break",
        "    fi",
        "    shift",
        "  done",
        "fi",
        'exit "$status"',
        "",
      ].join("\n"),
      { createNew: true, mode: 0o700 },
    );
    const gateway = await startVaultGateway({
      root,
      node,
      launcher,
      nativeCodexHome: run ? home : undefined,
      config: {
        gateway: {
          http: { endpoints: { chatCompletions: { enabled: true } } },
        },
        agents: {
          defaults: {
            model: { primary: "openai/" + MODEL, fallbacks: [] },
            models: { ["openai/" + MODEL]: { agentRuntime: { id: "codex" } } },
            memorySearch: { enabled: false },
          },
        },
        tools: { allow: ["moon_search", "moon_read"] },
        plugins: {
          allow: ["moon", "openai", "codex"],
          load: { paths: [plugin, codexPlugin] },
          slots: { contextEngine: "legacy", memory: "none" },
          entries: {
            moon: {
              enabled: true,
              config: {
                moonPath: shim,
                moonHome: join(root, "moon"),
                mode: "lexical",
                learningEnabled: false,
                embeddingEnabled: false,
              },
            },
            codex: {
              enabled: true,
              config: {
                supervision: { enabled: false },
                sessionCatalog: { enabled: false },
                appServer: {
                  transport: "stdio",
                  homeScope: "user",
                  command: codex,
                  args: serverArgs,
                  sandbox: "read-only",
                  approvalPolicy: "never",
                },
              },
            },
          },
        },
      },
    });
    try {
      const invoke = async (tool: string, args: object) => {
        const packet = await postVaultGateway(gateway, "/tools/invoke", {
          tool,
          args,
        }, () => "field pilot");
        if (!packet.ok || packet.result?.isError) {
          throw Error("Direct vault tool preflight failed.");
        }
        return JSON.parse(packet.result.content[0].text);
      };
      const found = await invoke("moon_search", { query: PUBLIC_QUERY });
      if (
        found.records?.[0]?.reference !== inputs.reference ||
        !(await invoke("moon_read", { reference: inputs.reference })).record
          ?.text?.includes(current) ||
        (await invoke("moon_read", { reference: earlier.reference })).record !==
          null
      ) throw Error("Correction visibility preflight failed.");
      const report = {
        status: run
          ? "running"
          : includedOnly
          ? "included_only_unavailable"
          : "preflight",
        gateway: gateway.version,
        engine: "legacy",
        requested_model: "openai/" + MODEL,
        direct_tool_preflight: "passed",
        native_account_checked: !!home,
        synthetic: true,
        chat_turns: 0,
        observations: [] as ReturnType<typeof score>[],
      };
      if (!run) {
        console.log(JSON.stringify(report, null, 2));
        return;
      }
      try {
        for (const test of ["corrected", "absent", "ordinary"] as const) {
          await Deno.writeTextFile(shim + ".calls", "");
          report.chat_turns++;
          // A unique session per question prevents an earlier answer carrying
          // the current reference into the next test. Never retry a dispatch.
          const turn = await postVaultGateway(gateway, "/v1/chat/completions", {
            model: "openclaw",
            user: crypto.randomUUID(),
            messages: [{ role: "user", content: prompts[test] }],
          }, () => "field pilot");
          const answer = turn.choices?.[0]?.message?.content;
          if (typeof answer !== "string") {
            throw Error("Gateway answer missing.");
          }
          const calls = (await Deno.readTextFile(shim + ".calls")).trim().split(
            "\n",
          ).filter(Boolean);
          report.observations.push(score(test, answer, calls, inputs));
        }
        report.status = report.observations.every((r) => r.correct)
          ? "pass"
          : "miss";
      } catch {
        // An interrupted dispatch may still consume allowance. Record it and stop.
        report.status = "incomplete";
      }
      console.log(JSON.stringify(report, null, 2));
      if (report.status !== "pass") Deno.exitCode = 1;
    } finally {
      await gateway.stop();
    }
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}
if (import.meta.main) {
  try {
    await pilot(Deno.args);
  } catch (e) {
    console.error(
      e instanceof Error && e.message === usage
        ? usage
        : "Field pilot failed; discard incomplete measurements. A dispatched turn may have consumed allowance.",
    );
    Deno.exitCode = 1;
  }
}
