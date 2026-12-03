import { readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { GoogleGenAI } from "@google/genai";
import SunCalc from "suncalc";
import { SYSTEM_PROMPT } from "./system.js";

// Tried in order, strongest reasoning first. When one is overloaded or
// failing, the next one gets the same request; each has its own free-tier
// limits. Groq's 120B goes first and gets longer: it reasons before answering
// and the solar-loads prompt is long. Gemini 3.8 Flash reasons better than the
// Lite models and its "high demand" 503 comes back fast, so it's tried before
// them. Groq's 20B follows the Lite models; it's fast but follows the
// prompt's rules less closely. Models whose provider key isn't set are
// skipped. Gemma is last: it keeps answering when Gemini is busy, but its
// reasons read worse. Gemini 2.5 Flash and 2.5 Flash Lite aren't offered to
// new API keys.
const MODELS = [
  { provider: "groq", model: "openai/gpt-oss-120b", timeoutMs: 20_000 },
  { provider: "gemini", model: "gemini-3.8-flash" },
  { provider: "gemini", model: "gemini-3.5-flash-lite" },
  { provider: "gemini", model: "gemini-3.1-flash-lite" },
  { provider: "groq", model: "openai/gpt-oss-20b" },
  { provider: "gemini", model: "gemini-3.7-flash" },
  { provider: "gemini", model: "gemini-3.6-flash" },
  { provider: "gemini", model: "gemini-3.5-flash" },
  { provider: "gemini", model: "gemma-4-26b-a4b-it" },
];
const ATTEMPT_TIMEOUT_MS = 12_000;
const LAST_MODEL_RESERVE_MS = 20_000;
const MIN_ATTEMPT_MS = 3_000;
const TOTAL_BUDGET_MS = 50_000;
// A bad key or a rejected request won't get better on the same provider's
// next model, so that provider is skipped for the rest of the call.
const PROVIDER_FATAL_STATUSES = new Set([400, 401, 403]);
const GROQ_URL = "https://api.groq.com/openai/v1/chat/completions";
const KEY_STATE_FILE = join(tmpdir(), "solar-hub-ai-keys.json");
const DEFAULT_COOLDOWN_MS = 10 * 60_000;
const MAX_COOLDOWN_MS = 6 * 60 * 60_000;

function readKeyState() {
  try {
    const state = JSON.parse(readFileSync(KEY_STATE_FILE, "utf8"));
    return { turn: Number(state.turn) || 0, cooling: state.cooling ?? {} };
  } catch {
    return { turn: 0, cooling: {} };
  }
}

function writeKeyState(state) {
  try {
    const now = Date.now();
    const cooling = Object.fromEntries(Object.entries(state.cooling).filter(([, until]) => until > now));
    writeFileSync(KEY_STATE_FILE, JSON.stringify({ turn: state.turn, cooling }));
  } catch {}
}

function cooldownMs(error) {
  const match = String(error.message).match(/try again in (?:(\d+)h)?(?:(\d+)m(?!s))?(?:([\d.]+)s)?/);
  if (!match) return DEFAULT_COOLDOWN_MS;
  if (!match.slice(1).some(Boolean)) return 60_000;
  const [hours, minutes, seconds] = match.slice(1).map((part) => Number(part ?? 0));
  return Math.min(MAX_COOLDOWN_MS, ((hours * 60 + minutes) * 60 + seconds) * 1000 + 5_000);
}

function isJsonFailure(error) {
  return String(error.message).includes("json_validate_failed");
}

// SunCalc picks the day whose solar noon is nearest, so just after midnight
// it still returns yesterday. Asking at local noon pins the calendar day.
export function sunInfo(lat, lon, date) {
  const noon = new Date(date.getFullYear(), date.getMonth(), date.getDate(), 12);
  const nextNoon = new Date(date.getFullYear(), date.getMonth(), date.getDate() + 1, 12);
  const today = SunCalc.getTimes(noon, lat, lon);
  const nextDay = SunCalc.getTimes(nextNoon, lat, lon);
  const altitudeDeg = (SunCalc.getPosition(date, lat, lon).altitude * 180) / Math.PI;
  return {
    today: { sunrise: today.sunrise.toISOString(), sunset: today.sunset.toISOString() },
    tomorrow: { sunrise: nextDay.sunrise.toISOString() },
    altitude_deg: altitudeDeg,
  };
}

async function readStdin() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  return Buffer.concat(chunks).toString("utf8");
}

// How long a model may take: early models get a short slot and always leave
// the reserve for the last one; the last one gets whatever is left.
function attemptTimeout(isLast, deadline, timeoutMs = ATTEMPT_TIMEOUT_MS) {
  const remaining = deadline - Date.now();
  return isLast ? remaining : Math.min(timeoutMs, remaining - LAST_MODEL_RESERVE_MS);
}

async function askGemini(apiKey, model, { schema, prompt }, signal) {
  const ai = new GoogleGenAI({ apiKey });
  const response = await ai.models.generateContent({
    model,
    contents: prompt,
    config: {
      systemInstruction: SYSTEM_PROMPT,
      responseMimeType: "application/json",
      responseSchema: schema,
      abortSignal: signal,
    },
  });
  return JSON.parse(response.text);
}

// Groq speaks the OpenAI Chat Completions API; strict JSON schema output
// needs every object, nested ones too, to forbid extra keys.
function strict(schema) {
  if (Array.isArray(schema)) return schema.map(strict);
  if (schema === null || typeof schema !== "object") return schema;
  const out = Object.fromEntries(Object.entries(schema).map(([key, value]) => [key, strict(value)]));
  return out.type === "object" ? { ...out, additionalProperties: false } : out;
}

async function askGroq(apiKey, model, { schema, prompt }, signal) {
  const response = await fetch(GROQ_URL, {
    method: "POST",
    headers: { Authorization: `Bearer ${apiKey}`, "Content-Type": "application/json" },
    signal,
    body: JSON.stringify({
      model,
      messages: [
        { role: "system", content: SYSTEM_PROMPT },
        { role: "user", content: prompt },
      ],
      response_format: {
        type: "json_schema",
        json_schema: { name: "decision", strict: true, schema: strict(schema) },
      },
    }),
  });
  const body = await response.json();
  if (!response.ok) {
    throw Object.assign(new Error(JSON.stringify(body.error ?? body)), { status: response.status });
  }
  return JSON.parse(body.choices[0].message.content);
}

const PROVIDERS = {
  gemini: { keyName: "GEMINI_API_KEY", ask: askGemini },
  groq: { keyName: "GROQ_API_KEY", ask: askGroq },
};

function keysFor(provider) {
  const first = process.env[PROVIDERS[provider].keyName];
  const extra = provider === "groq" ? (process.env.GROQ_EXTRA_API_KEYS ?? "").split("\n") : [];
  return [...new Set([first, ...extra].map((key) => key?.trim()).filter(Boolean))];
}

export async function generateStructured(request, only) {
  const chosen = only ? only.map((name) => MODELS.find(({ model }) => model === name)).filter(Boolean) : MODELS;
  const state = readKeyState();
  const now = Date.now();
  const available = chosen
    .flatMap((entry) => {
      const keys = keysFor(entry.provider).map((apiKey, keyIndex) => ({ ...entry, apiKey, slot: `${entry.provider}:${keyIndex}` }));
      const start = keys.length > 0 ? state.turn % keys.length : 0;
      return [...keys.slice(start), ...keys.slice(0, start)];
    })
    .filter(({ slot, model }) => !(state.cooling[`${slot}|${model}`] > now));
  state.turn += 1;
  if (available.length === 0) {
    writeKeyState(state);
    throw new Error(chosen.length === 0 || Object.keys(state.cooling).length === 0 ? "GROQ_API_KEY and GEMINI_API_KEY are not set" : "every AI key is rate-limited for now");
  }

  const deadline = Date.now() + TOTAL_BUDGET_MS;
  const failedProviders = new Set();
  let lastError = new Error("no model could be tried in time");
  for (const [index, { provider, model, timeoutMs, apiKey, slot }] of available.entries()) {
    const timeout = attemptTimeout(index === available.length - 1, deadline, timeoutMs);
    if (timeout < MIN_ATTEMPT_MS || failedProviders.has(slot)) continue;
    const { ask } = PROVIDERS[provider];
    const startedAt = Date.now();
    const label = `${model}${slot.endsWith(":0") ? "" : ` (key ${Number(slot.split(":")[1]) + 1})`}`;
    console.error(`Calling ${label}...`);
    try {
      const result = await ask(apiKey, model, request, AbortSignal.timeout(timeout));
      console.error(`Got a response from ${label} in ${Date.now() - startedAt}ms`);
      writeKeyState(state);
      return { result, model };
    } catch (error) {
      lastError = error;
      console.error(`${label} failed after ${Date.now() - startedAt}ms: ${error.status ?? error.name} ${String(error.message).slice(0, 200)}`);
      if (error.status === 429) state.cooling[`${slot}|${model}`] = Date.now() + cooldownMs(error);
      else if (PROVIDER_FATAL_STATUSES.has(error.status) && !isJsonFailure(error)) failedProviders.add(slot);
    }
  }
  writeKeyState(state);
  throw lastError;
}

export async function runAgent({ schema, buildPrompt, models }) {
  console.error("Reading input from stdin...");
  const raw = await readStdin();
  const input = JSON.parse(raw);
  console.error("Input:", input);

  const { result, model } = await generateStructured({ schema, prompt: buildPrompt(input) }, models);
  process.stdout.write(JSON.stringify({ ...result, model }));
  process.exit(0);
}

export function isMainModule(url) {
  return url === `file://${process.argv[1]}`;
}
