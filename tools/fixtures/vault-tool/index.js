// Development fixture loaded only by the isolated vault probe.
import { isAbsolute, join } from "node:path";

export default {
  id: "moon-vault-probe",
  register(api) {
    const { moonHome, moonPath } = api.pluginConfig ?? {};
    if (!isAbsolute(moonHome ?? "") || !isAbsolute(moonPath ?? "")) {
      throw new Error("An explicit Moon binary and fixture home are required");
    }
    api.registerTool({
      contextVersion: 2,
      create(ctx) {
        if (typeof ctx.assertInvocationCurrent !== "function") return null;
        const checkCurrent = () => {
          ctx.assertInvocationCurrent();
          if (ctx.memoryAudience && !ctx.assertMemoryAudienceCurrent) {
            throw new Error("Audience currency unavailable");
          }
          ctx.assertMemoryAudienceCurrent?.();
        };
        return {
          name: "moon_vault_probe",
          catalogMode: "direct-only",
          label: "Moon public vault probe",
          description: "Look up an explicitly published synthetic fixture.",
          parameters: {
            type: "object",
            properties: {
              query: { type: "string", minLength: 1, maxLength: 200 },
            },
            required: ["query"],
            additionalProperties: false,
          },
          async execute(_id, { query }, signal) {
            checkCurrent();
            if (
              typeof query !== "string" || !query.trim() || query.length > 200
            ) {
              throw new Error("Invalid probe query");
            }
            // Neither an operator invocation nor a host conversation selector
            // proves Moon's private destination-reader set. Always use public.
            const result = await api.runtime.system.runCommandWithTimeout([
              moonPath,
              "--home",
              moonHome,
              "--database",
              join(moonHome, "state", "moon.sqlite"),
              "--json",
              "recall-candidates",
              "--audience-json",
              "[]",
              "--mode",
              "lexical",
              "--limit",
              "3",
              "--max-chars",
              "1500",
            ], {
              input: JSON.stringify([{ text: query, temporal: false }]),
              timeoutMs: 5_000,
              signal,
            });
            checkCurrent();
            if (result.code !== 0) throw new Error("Public lookup failed");
            let packet;
            try {
              packet = JSON.parse(result.stdout);
            } catch {
              throw new Error("Expected a public packet");
            }
            if (
              packet?.public_only !== true || !Array.isArray(packet.candidates)
            ) {
              throw new Error("Expected a public packet");
            }
            const records = packet.candidates.map((
              { document_id, content },
            ) => ({
              id: document_id,
              text: content,
            }));
            const hostAudience = ctx.memoryAudience?.kind ?? "absent";
            return {
              content: [{
                type: "text",
                text: JSON.stringify({ records, hostAudience }),
              }],
              details: { hostAudience, visibility: "public" },
            };
          },
        };
      },
    }, { name: "moon_vault_probe", workspaceAccess: false });
  },
};
