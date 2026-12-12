// Shared opt-in native account route for synthetic field pilots.
import { dirname, join } from "node:path";
import { accountMode, RpcClient } from "./probe-codex-route.ts";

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

export async function stagePilotCodex(root: string, source: string) {
  const pkg = JSON.parse(await Deno.readTextFile(join(source, "package.json")));
  if (pkg.name !== "@openclaw/codex") {
    throw Error(
      "The native pilot requires the installed official Codex plugin.",
    );
  }
  // The host reserves the Codex harness for an installed plugin. A custom
  // plugins.load.paths entry can load its tools but cannot register its runtime.
  const extensions = join(root, "state", "extensions");
  await Deno.mkdir(extensions, { recursive: true, mode: 0o700 });
  // Keep the installed package's hoisted dependencies resolvable.
  await Deno.symlink(await Deno.realPath(source), join(extensions, "codex"));
}

export function pilotCodexEntry(codex: string) {
  return {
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
  };
}

export async function nativeAccount(
  binary: string,
  home: string,
  root: string,
) {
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
