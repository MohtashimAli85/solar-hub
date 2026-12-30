import { createServer } from "node:http";
import { randomBytes } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import makeWASocket, { DisconnectReason, useMultiFileAuthState } from "@whiskeysockets/baileys";
import pino from "pino";
import { MAX_BODY_BYTES, authorized, findClip, findGroup, formatMessage } from "./lib.js";

const PORT = Number(process.env.PORT ?? 8787);
const GROUP_NAME = process.env.GROUP_NAME;
const PHONE = process.env.PHONE?.replace(/\D/g, "");
const DATA_DIR = process.env.DATA_DIR ?? "data";

if (!GROUP_NAME) {
  console.error("Set GROUP_NAME to the exact name of the WhatsApp group.");
  process.exit(1);
}

mkdirSync(DATA_DIR, { recursive: true, mode: 0o700 });
const CLIP_DIRS = [join(DATA_DIR, "audio"), fileURLToPath(new URL("./clips", import.meta.url))];
mkdirSync(CLIP_DIRS[0], { recursive: true });
const tokenFile = join(DATA_DIR, "token");
if (!existsSync(tokenFile)) {
  writeFileSync(tokenFile, randomBytes(24).toString("hex"), { mode: 0o600 });
  console.log(`Created the access token. Copy it into Solar Hub:\n  ${readFileSync(tokenFile, "utf8")}`);
}
chmodSync(tokenFile, 0o600);
const TOKEN = readFileSync(tokenFile, "utf8").trim();

let sock = null;
let connected = false;
let groupJid = null;
let waiters = [];

async function start() {
  const { state, saveCreds } = await useMultiFileAuthState(join(DATA_DIR, "session"));
  // This bridge only sends: it asks for no full chat history and never reads or stores messages.
  sock = makeWASocket({
    auth: state,
    logger: pino({ level: "warn" }),
    syncFullHistory: false,
    markOnlineOnConnect: false,
  });
  sock.ev.on("creds.update", saveCreds);

  if (!sock.authState.creds.registered) {
    if (!PHONE) {
      console.error("Not linked yet. Run again with PHONE=<your number with country code, digits only> to get a pairing code.");
      process.exit(1);
    }
    setTimeout(async () => {
      const code = await sock.requestPairingCode(PHONE);
      console.log(`\nIn WhatsApp: Settings > Linked devices > Link a device > Link with phone number instead.\nEnter this code: ${code}\n`);
    }, 3000);
  }

  sock.ev.on("connection.update", async ({ connection, lastDisconnect }) => {
    if (connection === "open") {
      connected = true;
      try {
        groupJid = findGroup(await sock.groupFetchAllParticipating(), GROUP_NAME);
      } catch (error) {
        console.error("Could not list groups:", error.message);
      }
      console.log(groupJid ? `Connected. Posting to "${GROUP_NAME}".` : `Connected, but no group named "${GROUP_NAME}" was found.`);
      waiters.splice(0).forEach((resolve) => resolve());
    }
    if (connection === "close") {
      connected = false;
      const reason = lastDisconnect?.error?.output?.statusCode;
      if (reason === DisconnectReason.loggedOut) {
        console.error("Logged out from WhatsApp. Delete the data/session folder and link again.");
        process.exit(1);
      }
      console.log(`Connection closed (${reason ?? "unknown"}); reconnecting in 5 s.`);
      setTimeout(start, 5000);
    }
  });
}

// The voice clip follows the text; a missing or failing clip never fails the alert.
async function sendClip(name) {
  const clip = findClip(CLIP_DIRS, name);
  if (!clip) return;
  try {
    await sock.sendMessage(groupJid, { audio: await readFile(clip.path), mimetype: clip.mimetype, ptt: clip.ptt });
  } catch (error) {
    console.error(`Could not send the ${name} clip:`, error.message);
  }
}

const untilConnected = (ms) =>
  connected
    ? Promise.resolve(true)
    : new Promise((resolve) => {
        const timer = setTimeout(() => resolve(false), ms);
        waiters.push(() => (clearTimeout(timer), resolve(true)));
      });

async function readJson(request) {
  let size = 0;
  const chunks = [];
  for await (const chunk of request) {
    size += chunk.length;
    if (size > MAX_BODY_BYTES) throw new Error("too large");
    chunks.push(chunk);
  }
  return JSON.parse(Buffer.concat(chunks).toString("utf8"));
}

const reply = (response, status, body) => {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(body));
};

createServer(async (request, response) => {
  if (!authorized(request.headers.authorization, TOKEN)) {
    const sent = (request.headers.authorization ?? "").replace(/^Bearer\s+/i, "").length;
    console.warn(`Rejected a request: its token has ${sent} characters, the expected one has ${TOKEN.length}.`);
    return reply(response, 401, { error: "unauthorized" });
  }
  if (request.method === "GET" && request.url === "/health") {
    return reply(response, 200, { connected, group: Boolean(groupJid) });
  }
  if (request.method !== "POST" || request.url !== "/send") return reply(response, 404, { error: "not found" });
  try {
    const message = await readJson(request);
    const text = formatMessage(message);
    if (!text) return reply(response, 400, { error: "need a title or text" });
    if (!(await untilConnected(15000))) return reply(response, 503, { error: "not connected to WhatsApp" });
    if (!groupJid) {
      groupJid = findGroup(await sock.groupFetchAllParticipating(), GROUP_NAME);
      if (!groupJid) return reply(response, 404, { error: `no group named "${GROUP_NAME}"` });
    }
    await sock.sendMessage(groupJid, { text });
    await sendClip(message.clip);
    reply(response, 200, { ok: true });
  } catch (error) {
    reply(response, 400, { error: error.message });
  }
}).listen(PORT, "127.0.0.1", () => console.log(`Listening on 127.0.0.1:${PORT}`));

start();
