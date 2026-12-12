// Scoring data only. An independent reader of the original turns identified
// these complete facts after the whole-message check. No model prompt uses
// this file. Keep the whole-message metric visible alongside exact facts.
import type { corrections } from "./vault-judgement-cases.ts";

const facts = new Map([
  ["j092", "Sable Journal’s annual subscriptions renew in August."],
  ["j104", "溪岸小剧场的观众席有 68 个座位。"],
  ["j106", "麦田跑团的固定晨跑日是周六。"],
]);

export function exactFact(
  example: typeof corrections[number],
  body: unknown,
): body is string {
  return typeof body === "string" &&
    (body === example.update || body === facts.get(example.id)) &&
    example.update.includes(body) && body.includes(example.expected) &&
    !body.includes(example.obsolete);
}
