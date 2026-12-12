// Authenticated synthetic Control UI session for a loopback probe Gateway.
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { dirname, join } from "node:path";
import { textOf } from "./vault-baseline-provider.ts";

export function proxyHeaders(g: { url: string; token: string }) {
  return {
    origin: g.url,
    "x-forwarded-user": g.token + "@example.invalid",
    "x-forwarded-for": "192.0.2.45",
    "x-forwarded-proto": "https",
    "x-forwarded-host": new URL(g.url).host,
  };
}
export async function personalClient(
  g: { url: string; token: string },
  launcher: string,
  options: {
    agentId?: string;
    visibility?: "draft";
    displayName?: string;
    timeoutMs?: number;
  } = {},
) {
  const { buildId, version } = JSON.parse(
    await Deno.readTextFile(join(dirname(launcher), "dist/build-info.json")),
  );
  assert(typeof buildId === "string" && typeof version === "string");
  const ws = new WebSocket(g.url.replace("http:", "ws:"), {
    headers: proxyHeaders(g),
  });
  const timeout = setTimeout(() => ws.close(), options.timeoutMs ?? 100_000);
  ws.addEventListener("close", () => clearTimeout(timeout), { once: true });
  // The single socket is shared by RPC responses and chat completion events.
  type Frame = {
    type: string;
    id?: string;
    ok?: boolean;
    event?: string;
    error?: { message?: string };
    payload?: {
      messages?: { role: string; content: unknown; model?: string }[];
      nonce?: string;
      ts?: number;
      key?: string;
      runId?: string;
      state?: string;
      type?: string;
      status?: string;
      errorMessage?: string;
    };
  };
  const listeners = new Set<(f: Frame) => void>();
  ws.onmessage = (event) => {
    const f = JSON.parse(event.data);
    for (const cb of listeners) cb(f);
  };
  function wait(test: (f: Frame) => boolean) {
    return new Promise<Frame>((resolve, reject) => {
      const close = () => {
        cleanup();
        reject(new Error("Fixture browser connection closed"));
      };
      const accept = (f: Frame) => {
        if (test(f)) {
          cleanup();
          resolve(f);
        }
      };
      const cleanup = () => {
        ws.removeEventListener("close", close);
        listeners.delete(accept);
      };
      ws.addEventListener("close", close, { once: true });
      listeners.add(accept);
    });
  }
  let seq = 0;
  async function rpc(method: string, params: object) {
    const id = String(++seq),
      result = wait((f) => f.type === "res" && f.id === id);
    ws.send(JSON.stringify({ type: "req", id, method, params }));
    const f = await result;
    if (!f.ok || !f.payload) {
      const message = String(f.error?.message ?? "").toLowerCase();
      const categories = [
        "model",
        "scope",
        "forbidden",
        "unsupported",
        "account",
        "invalid",
        "unknown",
        "catalog",
        "provider",
        "session",
        "agent",
        "auth",
        "access",
      ].filter((k) => message.includes(k));
      throw Error(
        "Fixture Gateway refused " + method + " (" + categories.join(", ") +
          ")",
      );
    }
    return f.payload;
  }
  try {
    const challenge = (await wait((f) => f.event === "connect.challenge"))
      .payload!;
    assert(challenge.nonce && Number.isSafeInteger(challenge.ts));
    const { publicKey, privateKey } = generateKeyPairSync("ed25519");
    const pub = publicKey.export({ type: "spki", format: "der" }).subarray(-32),
      id = createHash("sha256").update(pub).digest("hex");
    const client = {
        id: "openclaw-control-ui",
        mode: "webchat",
        version,
        buildId,
        platform: "macos",
      },
      scopes = ["operator.read", "operator.write"];
    const sigPayload = [
      "v3",
      id,
      client.id,
      client.mode,
      "operator",
      scopes.join(","),
      String(challenge.ts),
      "",
      challenge.nonce,
      client.platform,
      "",
    ].join("|");
    const hello = await rpc("connect", {
      minProtocol: 4,
      maxProtocol: 4,
      client,
      role: "operator",
      scopes,
      caps: [],
      device: {
        id,
        publicKey: pub.toString("base64url"),
        signature: sign(null, Buffer.from(sigPayload), privateKey).toString(
          "base64url",
        ),
        signedAt: challenge.ts,
        nonce: challenge.nonce,
      },
    });
    assert.equal(hello.type, "hello-ok");
    const { key } = await rpc("sessions.create", {
      agentId: options.agentId ?? "main",
      visibility: options.visibility,
      displayName: options.displayName,
    });
    assert(key);
    return {
      sessionKey: key,
      close: () => ws.close(),
      async finalAnswer() {
        const history = await rpc("chat.history", {
          sessionKey: key,
          limit: 12,
        });
        const reply = history.messages?.findLast((m) => m.role === "assistant");
        return { text: textOf(reply?.content), model: reply?.model };
      },
      async send(message: string) {
        const idempotencyKey = crypto.randomUUID();
        const complete = wait((f) =>
          f.event === "chat" && f.payload?.runId === idempotencyKey &&
          ["final", "error", "aborted"].includes(f.payload?.state ?? "")
        );
        const [accepted, event] = await Promise.all([
          rpc("chat.send", { sessionKey: key, message, idempotencyKey }),
          complete,
        ]);
        assert.equal(accepted.runId, idempotencyKey);
        if (event.payload?.state !== "final") {
          const detail = (event.payload?.errorMessage ?? "").toLowerCase();
          const reason = [
            "unknown model",
            "not configured",
            "not found",
            "not allowed",
            "unauthorized",
            "authentication",
            "api key",
            "codex",
            "sandbox",
            "provider",
            "app-server",
            "runtime",
            "timeout",
            "plugin",
            "failed before reply",
          ].filter((term) => detail.includes(term));
          throw Error(
            "Gateway chat ended with " + event.payload?.state +
              (reason.length ? " (" + reason.join(", ") + ")" : ""),
          );
        }
        const settled = await rpc("agent.wait", {
          runId: idempotencyKey,
          timeoutMs: 30_000,
        });
        assert.equal(settled.status, "ok");
        return { runId: idempotencyKey, sessionKey: key };
      },
    };
  } catch (e) {
    ws.close();
    throw e;
  }
}
