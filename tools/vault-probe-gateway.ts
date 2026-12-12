// Developer probes use the explicitly selected OpenClaw package and its Node
// host. Nothing here is installed with Moon.
import { delimiter, dirname, isAbsolute, join } from "node:path";

type ProbeConfig = {
  gateway?: { http?: Record<string, unknown> };
  agents: {
    defaults: Record<string, unknown>;
    list?: Record<string, unknown>[];
  };
  plugins: Record<string, unknown>;
  tools: Record<string, unknown>;
  models?: Record<string, unknown>;
  memory?: Record<string, unknown>;
};

export async function postVaultGateway(
  gateway: { url: string; token: string },
  path: string,
  args: object,
  diagnostic: () => string,
) {
  const response = await fetch(gateway.url + path, {
    method: "POST",
    redirect: "error",
    signal: AbortSignal.timeout(45_000),
    headers: {
      authorization: "Bearer " + gateway.token,
      "content-type": "application/json",
    },
    body: JSON.stringify(args),
  });
  if (!response.ok) {
    await response.body?.cancel();
    throw new Error(
      `Gateway ${path} returned HTTP ${response.status} (${diagnostic()})`,
    );
  }
  try {
    return await response.json();
  } catch {
    throw new Error("Invalid Gateway JSON response");
  }
}

// Timings end at the first nonempty text delta and the final [DONE] marker.
export async function streamVaultTurn(
  host: { url: string; token: string },
  user: string,
  prompt: string,
) {
  const start = performance.now();
  const r = await fetch(host.url + "/v1/chat/completions", {
    method: "POST",
    redirect: "error",
    headers: {
      "content-type": "application/json",
      authorization: "Bearer " + host.token,
    },
    body: JSON.stringify({
      model: "openclaw",
      user: user,
      stream: true,
      messages: [{
        role: "user",
        content: prompt,
      }],
    }),
    signal: AbortSignal.timeout(60_000),
  });
  if (!r.ok || !r.body) throw Error("Gateway returned HTTP " + r.status);
  let pending = "",
    answer = "",
    firstMs: number | undefined,
    finalMs: number | undefined;
  for await (const chunk of r.body.pipeThrough(new TextDecoderStream())) {
    pending += chunk;
    const lines = pending.split("\n");
    pending = lines.pop()!;
    for (const line of lines) {
      if (!line.startsWith("data:")) continue;
      const json = line.slice(5).trim();
      if (json === "[DONE]") {
        finalMs = performance.now() - start;
        continue;
      }
      const event = JSON.parse(json);
      if (event.error) {
        throw Error("Gateway reported a failed agent turn");
      }
      const delta = event.choices?.[0]?.delta?.content;
      if (typeof delta === "string" && delta.length) {
        firstMs ??= performance.now() - start;
        answer += delta;
      }
    }
  }
  if (firstMs === undefined || finalMs === undefined || firstMs > finalMs) {
    throw new Error("Incomplete Gateway response stream");
  }
  return { start, answer, firstMs, finalMs };
}

export async function startVaultGateway(options: {
  root: string;
  node: string;
  launcher: string;
  config: ProbeConfig;
  personalWebchat?: boolean;
  readyTimeoutMs?: number;
  // Only an explicitly requested real-model pilot uses native ChatGPT login.
  nativeCodexHome?: string;
}) {
  const { root, node, launcher, config } = options;
  if (![root, node, launcher].every(isAbsolute)) {
    throw new Error(
      "The probe root, Node executable and OpenClaw launcher must be absolute paths",
    );
  }
  for (const name of ["state", "workspace", "tmp"]) {
    await Deno.mkdir(join(root, name), { recursive: true, mode: 0o700 });
  }
  const socket = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = socket.addr.port;
  socket.close();
  const url = `http://127.0.0.1:${port}`;
  const token = crypto.randomUUID();
  const configPath = join(root, "state", "openclaw.json");
  const env = {
    PATH: [dirname(node), "/usr/bin", "/bin"].join(delimiter),
    HOME: root,
    TMPDIR: join(root, "tmp"),
    XDG_CACHE_HOME: join(root, "cache"),
    CODEX_HOME: options.nativeCodexHome ?? join(root, "codex"),
    OPENCLAW_HOME: root,
    OPENCLAW_STATE_DIR: join(root, "state"),
    OPENCLAW_CONFIG_PATH: configPath,
    ...(options.personalWebchat ? {} : { OPENCLAW_GATEWAY_TOKEN: token }),
    OPENCLAW_RELEASE_LAUNCHER_FORWARDED: "1",
    OPENCLAW_NO_RESPAWN: "1",
    OPENCLAW_NO_AUTO_UPDATE: "1",
    OPENCLAW_DISABLE_BONJOUR: "1",
    OPENCLAW_SKIP_CHANNELS: "1",
    OPENCLAW_EXEC_SHELL_SNAPSHOT: "0",
    DO_NOT_TRACK: "1",
  };
  await Deno.writeTextFile(
    configPath,
    JSON.stringify({
      ...config,
      gateway: {
        ...config.gateway,
        mode: "local",
        bind: "loopback",
        port,
        ...(options.personalWebchat
          ? {
            // Isolated peer-only fixture. A new, unguessable subject is minted for
            // each Gateway; the real host creates and authenticates its profile.
            trustedProxies: ["127.0.0.1"],
            auth: {
              mode: "trusted-proxy",
              trustedProxy: {
                userHeader: "x-forwarded-user",
                allowLoopback: true,
                allowUsers: [token + "@example.invalid"],
                deviceAutoApprove: {
                  enabled: true,
                  scopes: ["operator.read", "operator.write"],
                },
              },
              identityScopes: {
                [token + "@example.invalid"]: [
                  "operator.read",
                  "operator.write",
                ],
              },
            },
            controlUi: { enabled: true, allowedOrigins: [url] },
          }
          : { auth: { mode: "token" }, controlUi: { enabled: false } }),
      },
      agents: {
        ...config.agents,
        defaults: {
          ...config.agents.defaults,
          workspace: join(root, "workspace"),
          skipBootstrap: true,
          heartbeat: { every: "0m" },
        },
      },
      browser: { enabled: false },
      cron: { enabled: false },
      discovery: { mdns: { mode: "off" } },
      update: { checkOnStart: false },
      telemetry: { enabled: false },
      logging: { file: join(root, "gateway.log"), consoleLevel: "silent" },
    }),
    { createNew: true, mode: 0o600 },
  );

  const launch = { cwd: root, env, clearEnv: true, stderr: "null" as const };
  const info = await new Deno.Command(node, {
    ...launch,
    args: [launcher, "--version"],
    signal: AbortSignal.timeout(15_000),
  }).output();
  const version = new TextDecoder().decode(info.stdout).trim();
  if (!info.success || !/^OpenClaw [\w.+ ()-]{1,80}$/.test(version)) {
    throw new Error("Could not identify the isolated OpenClaw host");
  }

  const child = new Deno.Command(node, {
    ...launch,
    args: [launcher, "gateway", "run"],
    stdout: "null",
  }).spawn();
  let exited = false;
  const status = child.status.then((result) => {
    exited = true;
    return result;
  });
  async function stop() {
    if (exited) return;
    function kill(signal: Deno.Signal) {
      try {
        child.kill(signal);
      } catch (err) {
        if (!(err instanceof Deno.errors.NotFound)) throw err;
      }
    }
    kill("SIGTERM");
    const forceStop = setTimeout(() => kill("SIGKILL"), 5_000);
    try {
      await status;
    } finally {
      clearTimeout(forceStop);
    }
  }
  try {
    const deadline = performance.now() + (options.readyTimeoutMs ?? 60_000);
    while (performance.now() < deadline && !exited) {
      const health = await fetch(url + "/readyz", {
        redirect: "error",
        signal: AbortSignal.timeout(1_000),
      }).catch(() => null);
      await health?.body?.cancel();
      if (health?.ok && !exited) return { url, token, version, stop };
      await new Promise((resolve) => setTimeout(resolve, 150));
    }
    throw new Error(
      exited
        ? "Isolated Gateway exited before readiness"
        : "Isolated Gateway readiness timed out",
    );
  } catch (err) {
    await stop();
    throw err;
  }
}
