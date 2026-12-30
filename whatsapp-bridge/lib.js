import { timingSafeEqual } from "node:crypto";
import { existsSync } from "node:fs";
import { join } from "node:path";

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

const CLIP_TYPES = {
  ogg: { mimetype: "audio/ogg; codecs=opus", ptt: true },
  opus: { mimetype: "audio/ogg; codecs=opus", ptt: true },
  mp3: { mimetype: "audio/mpeg", ptt: false },
  m4a: { mimetype: "audio/mp4", ptt: false },
};

// A clip is a file named after the alert (grid_off.ogg, grid_on.mp3...), looked
// for in each folder in turn, so your own recording wins over the built-in one.
export function findClip(dirs, name) {
  if (typeof name !== "string" || !/^[a-z_]{1,32}$/.test(name)) return null;
  for (const dir of dirs) {
    for (const [extension, type] of Object.entries(CLIP_TYPES)) {
      const path = join(dir, `${name}.${extension}`);
      if (existsSync(path)) return { path, ...type };
    }
  }
  return null;
}

export function findGroup(groups, name) {
  const wanted = name.trim().toLowerCase();
  return Object.values(groups).find((group) => group.subject?.trim().toLowerCase() === wanted)?.id ?? null;
}
