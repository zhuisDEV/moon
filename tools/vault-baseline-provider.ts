// Wire response from the loopback-only scripted model used by the vault probes.
export function fixtureCompletion(
  model: string,
  delta: { content?: string; tool_calls?: unknown[] },
  stream: boolean,
): Response {
  const base = { id: "chatcmpl-vault-fixture", model, created: 1 };
  const finish = delta.tool_calls ? "tool_calls" : "stop";
  const message = { role: "assistant", ...delta };
  if (!stream) {
    return Response.json({
      ...base,
      object: "chat.completion",
      choices: [{ index: 0, message, finish_reason: finish }],
    });
  }
  function event(part: object, reason: string | null) {
    const chunk = {
      ...base,
      object: "chat.completion.chunk",
      choices: [{ index: 0, delta: part, finish_reason: reason }],
    };
    return "data: " + JSON.stringify(chunk) + "\n\n";
  }
  return new Response(
    event(message, null) + event({}, finish) + "data: [DONE]\n\n",
    { headers: { "content-type": "text/event-stream" } },
  );
}

// OpenClaw may send either a text string or an array of multipart text blocks.
export function textOf(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content.map((part) => typeof part?.text === "string" ? part.text : "")
    .join("\n");
}

// Explicit stock harness and a single local provider without fallback routes.
export function fixtureModels(baseUrl: string, model: string) {
  return {
    mode: "replace",
    providers: {
      fixture: {
        baseUrl,
        apiKey: "local-fixture",
        api: "openai-completions",
        agentRuntime: { id: "openclaw" },
        models: [
          {
            id: model,
            name: model,
            reasoning: false,
            input: ["text"],
            contextWindow: 64000,
            maxTokens: 4096,
          },
        ],
      },
    },
  };
}
