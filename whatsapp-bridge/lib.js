import { timingSafeEqual } from "node:crypto";

export const MAX_BODY_BYTES = 4096;

export function authorized(header, token) {
  const given = Buffer.from((header ?? "").replace(/^Bearer\s+/i, ""));
  const wanted = Buffer.from(token);
  return given.length === wanted.length && timingSafeEqual(given, wanted);
}

export function formatMessage({ title, body, text }, now = new Date()) {
  if (typeof text === "string" && text.trim()) return text.trim();
  if (typeof title !== "string" || !title.trim()) return null;
  const time = now.toLocaleString("en-GB", { weekday: "short", day: "numeric", month: "short", hour: "numeric", minute: "2-digit", hour12: true });
  const detail = typeof body === "string" && body.trim() ? `\n${body.trim()}` : "";
  return `*${title.trim()}*${detail}\n_${time}_`;
}

export function findGroup(groups, name) {
  const wanted = name.trim().toLowerCase();
  return Object.values(groups).find((group) => group.subject?.trim().toLowerCase() === wanted)?.id ?? null;
}
