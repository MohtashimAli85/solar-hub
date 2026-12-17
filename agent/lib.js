import { readFileSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { generateText, jsonSchema, Output } from "ai";
import { createAnthropic } from "@ai-sdk/anthropic";
import { createDeepSeek } from "@ai-sdk/deepseek";
import { createGoogleGenerativeAI } from "@ai-sdk/google";
import { createGroq } from "@ai-sdk/groq";
import { createMistral } from "@ai-sdk/mistral";
import { createOpenAI } from "@ai-sdk/openai";
import { createOpenAICompatible } from "@ai-sdk/openai-compatible";
import { createXai } from "@ai-sdk/xai";
import SunCalc from "suncalc";
import { listModels } from "./catalog.js";
import { buildLadder, entriesFromEnv, expandKeys } from "./providers.js";
import { SYSTEM_PROMPT } from "./system.js";

const ATTEMPT_TIMEOUT_MS = 12_000;
const LAST_MODEL_RESERVE_MS = 20_000;
const MIN_ATTEMPT_MS = 3_000;
const TOTAL_BUDGET_MS = 50_000;
// A bad key or a rejected request won't get better on the same provider's
// next model, so that provider is skipped for the rest of the call.
const PROVIDER_FATAL_STATUSES = new Set([400, 401, 403]);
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
  return `${error.message} ${error.responseBody ?? ""}`.includes("json_validate_failed");
}

function surfaced(error) {
  const status = error?.statusCode ?? error?.cause?.statusCode ?? error?.status;
  const responseBody = error?.responseBody ?? error?.cause?.responseBody;
  if (status === undefined && responseBody === undefined) return error;
  return Object.assign(new Error(error.message), { status, responseBody, name: error.name });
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

// Strict JSON schema output, as Groq and the OpenAI family require it, needs
// every object, nested ones too, to forbid extra keys.
export function strict(schema) {
  if (Array.isArray(schema)) return schema.map(strict);
  if (schema === null || typeof schema !== "object") return schema;
  const out = Object.fromEntries(Object.entries(schema).map(([key, value]) => [key, strict(value)]));
  return out.type === "object" ? { ...out, additionalProperties: false } : out;
}

function createModel({ provider, model, baseUrl, apiKey }) {
  const settings = { apiKey: apiKey ?? undefined, ...(baseUrl ? { baseURL: baseUrl } : {}) };
  switch (provider) {
    case "gemini":
      return createGoogleGenerativeAI(settings)(model);
    case "groq":
      return createGroq(settings)(model);
    case "openai":
      return baseUrl ? createOpenAI(settings).chat(model) : createOpenAI(settings)(model);
    case "anthropic":
      return createAnthropic(settings)(model);
    case "mistral":
      return createMistral(settings)(model);
    case "deepseek":
      return createDeepSeek(settings)(model);
    case "xai":
      return createXai(settings)(model);
    default:
      return createOpenAICompatible({ name: provider, baseURL: baseUrl, apiKey: apiKey ?? undefined, supportsStructuredOutputs: true })(model);
  }
}

async function chooseModel({ provider, model, baseUrl, apiKey }) {
  if (model) return model;
  try {
    const [first] = await listModels({ provider, baseUrl, apiKey });
    if (first) return first;
  } catch {}
  throw new Error(`No model is chosen for ${provider} and it has none to offer; pick one in the AI provider settings`);
}

export async function askModel(target, { schema, prompt, instructions }, signal) {
  const model = await chooseModel(target);
  try {
    const { output } = await generateText({
      model: createModel({ ...target, model }),
      instructions: instructions ?? SYSTEM_PROMPT,
      prompt,
      output: Output.object({ schema: jsonSchema(target.provider === "gemini" ? schema : strict(schema)) }),
      abortSignal: signal,
      maxRetries: 0,
    });
    return { result: output, model };
  } catch (error) {
    throw surfaced(error);
  }
}

export async function generateStructured(request, strongOnly) {
  const ladder = buildLadder(entriesFromEnv(process.env), strongOnly);
  const state = readKeyState();
  const now = Date.now();
  const available = ladder
    .flatMap((rung) => expandKeys(rung, state.turn))
    .filter(({ slot, model }) => !(state.cooling[`${slot}|${model}`] > now));
  state.turn += 1;
  if (available.length === 0) {
    writeKeyState(state);
    throw new Error(ladder.length === 0 || Object.keys(state.cooling).length === 0 ? "no AI provider is configured" : "every AI key is rate-limited for now");
  }

  const deadline = Date.now() + TOTAL_BUDGET_MS;
  const failedProviders = new Set();
  let lastError = new Error("no model could be tried in time");
  for (const [index, target] of available.entries()) {
    const { model, timeoutMs, slot, keyIndex } = target;
    const timeout = attemptTimeout(index === available.length - 1, deadline, timeoutMs);
    if (timeout < MIN_ATTEMPT_MS || failedProviders.has(slot)) continue;
    const startedAt = Date.now();
    const name = model ?? target.provider;
    const label = `${name}${keyIndex === 0 ? "" : ` (key ${keyIndex + 1})`}`;
    console.error(`Calling ${label}...`);
    try {
      const { result, model: answered } = await askModel(target, request, AbortSignal.timeout(timeout));
      console.error(`Got a response from ${label} in ${Date.now() - startedAt}ms`);
      writeKeyState(state);
      return { result, model: answered };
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

export async function runAgent({ schema, buildPrompt, strongOnly }) {
  console.error("Reading input from stdin...");
  const raw = await readStdin();
  const input = JSON.parse(raw);
  console.error("Input:", input);

  const { result, model } = await generateStructured({ schema, prompt: buildPrompt(input) }, strongOnly);
  process.stdout.write(JSON.stringify({ ...result, model }));
  process.exit(0);
}

export function isMainModule(url, entry = process.argv[1]) {
  if (!entry) return false;
  try {
    return realpathSync(fileURLToPath(url)) === realpathSync(resolve(entry));
  } catch {
    return false;
  }
}
