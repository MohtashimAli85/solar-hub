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
const DEFAULT_RUNGS = {
  groq: [
    { model: "openai/gpt-oss-120b", slot: 0, timeoutMs: 20_000, loads: true, loadsSlot: 0 },
    { model: "openai/gpt-oss-20b", slot: 4, loads: true, loadsSlot: 5 },
  ],
  gemini: [
    { model: "gemini-3.8-flash", slot: 1, loads: true, loadsSlot: 1 },
    { model: "gemini-3.5-flash-lite", slot: 2 },
    { model: "gemini-3.1-flash-lite", slot: 3 },
    { model: "gemini-3.7-flash", slot: 5, loads: true, loadsSlot: 2 },
    { model: "gemini-3.6-flash", slot: 6, loads: true, loadsSlot: 3 },
    { model: "gemini-3.5-flash", slot: 7, loads: true, loadsSlot: 4 },
    { model: "gemma-4-26b-a4b-it", slot: 8 },
  ],
  openai: [
    { model: "gpt-5.4-mini", slot: 0, timeoutMs: 20_000 },
    { model: "gpt-5.4-nano", slot: 4, timeoutMs: 20_000 },
  ],
  anthropic: [
    { model: "claude-sonnet-5-5", slot: 0, timeoutMs: 20_000 },
    { model: "claude-haiku-5-5", slot: 4 },
  ],
  mistral: [
    { model: "mistral-small-latest", slot: 0 },
    { model: "mistral-medium-latest", slot: 4 },
  ],
  deepseek: [
    { model: "deepseek-v4-flash", slot: 0, timeoutMs: 20_000 },
    { model: "deepseek-v4-pro", slot: 4, timeoutMs: 30_000 },
  ],
  xai: [
    { model: "grok-4-1-fast-non-reasoning", slot: 0 },
    { model: "grok-4-1-fast-reasoning", slot: 4, timeoutMs: 20_000 },
  ],
  openrouter: [
    { model: "openai/gpt-5.4-mini", slot: 0, timeoutMs: 20_000 },
    { model: "google/gemini-3.5-flash", slot: 4 },
  ],
  ollama: [{ model: null, slot: 0, timeoutMs: 30_000 }],
  lmstudio: [{ model: null, slot: 0, timeoutMs: 30_000 }],
  custom: [{ model: null, slot: 0, timeoutMs: 20_000 }],
};

const BASE_URLS = {
  openrouter: "https://openrouter.ai/api/v1",
  ollama: "http://localhost:11434/v1",
  lmstudio: "http://localhost:1234/v1",
};

const KEYLESS = new Set(["ollama", "lmstudio", "custom"]);
const FILTERED_BY_LOADS = new Set(["groq", "gemini"]);

export const PROVIDER_IDS = Object.keys(DEFAULT_RUNGS);

function clean(value) {
  const text = typeof value === "string" ? value.trim() : "";
  return text === "" ? null : text;
}

export function normalizeEntry(raw) {
  if (raw === null || typeof raw !== "object") return null;
  const provider = clean(raw.provider)?.toLowerCase();
  if (!provider || !(provider in DEFAULT_RUNGS)) return null;
  const baseUrl = (clean(raw.baseUrl) ?? BASE_URLS[provider] ?? null)?.replace(/\/+$/, "") ?? null;
  if (provider === "custom" && baseUrl === null) return null;
  return { provider, model: clean(raw.model), apiKey: clean(raw.apiKey), baseUrl };
}

export function entriesFromEnv(env) {
  const raw = clean(env.SOLAR_HUB_AI_PROVIDERS);
  if (raw !== null) {
    let parsed;
    try {
      parsed = JSON.parse(raw);
    } catch {
      throw new Error("SOLAR_HUB_AI_PROVIDERS is not valid JSON");
    }
    if (!Array.isArray(parsed)) throw new Error("SOLAR_HUB_AI_PROVIDERS must be a JSON array");
    if (parsed.length > 0) return parsed;
  }
  const extra = (env.GROQ_EXTRA_API_KEYS ?? "").split("\n");
  return [
    { provider: "groq", model: null, apiKey: env.GROQ_API_KEY ?? null, baseUrl: null },
    { provider: "gemini", model: null, apiKey: env.GEMINI_API_KEY ?? null, baseUrl: null },
    ...extra.map((apiKey) => ({ provider: "groq", model: null, apiKey, baseUrl: null })),
  ];
}

function hash(text) {
  let value = 5381;
  for (const char of text) value = ((value << 5) + value + char.codePointAt(0)) >>> 0;
  return value.toString(36);
}

export function buildLadder(entries, strongOnly = false) {
  const groups = new Map();
  entries.forEach((raw, position) => {
    const entry = normalizeEntry(raw);
    if (!entry) return;
    const identity = JSON.stringify([entry.provider, entry.model, entry.baseUrl]);
    const group = groups.get(identity) ?? { ...entry, position, keys: [] };
    groups.set(identity, group);
    if (entry.apiKey !== null) group.keys.push(entry.apiKey);
    else if (KEYLESS.has(entry.provider)) group.keys.push(null);
  });

  const rungs = [];
  for (const group of groups.values()) {
    const keys = [...new Set(group.keys)];
    if (keys.length === 0) continue;
    const isDefaultBuiltin = group.model === null && group.baseUrl === null;
    const id = isDefaultBuiltin ? group.provider : `${group.provider}#${hash(`${group.model}|${group.baseUrl}`)}`;
    const base = { provider: group.provider, baseUrl: group.baseUrl, keys, id };
    if (group.model !== null) {
      rungs.push({ ...base, model: group.model, order: 0, position: group.position, index: 0 });
      continue;
    }
    DEFAULT_RUNGS[group.provider]
      .filter((rung) => !strongOnly || !FILTERED_BY_LOADS.has(group.provider) || rung.loads)
      .forEach((rung, index) => {
        const order = strongOnly && FILTERED_BY_LOADS.has(group.provider) ? rung.loadsSlot : rung.slot;
        rungs.push({ ...base, model: rung.model, timeoutMs: rung.timeoutMs, order, position: group.position, index });
      });
  }
  return rungs
    .sort((a, b) => a.order - b.order || a.position - b.position || a.index - b.index)
    .map(({ order, position, index, ...rung }) => rung);
}

export function expandKeys(rung, turn) {
  const keys = rung.keys.map((apiKey, keyIndex) => ({
    provider: rung.provider,
    model: rung.model,
    baseUrl: rung.baseUrl,
    timeoutMs: rung.timeoutMs,
    apiKey,
    keyIndex,
    slot: `${rung.id}:${keyIndex}`,
  }));
  const start = keys.length > 0 ? turn % keys.length : 0;
  return [...keys.slice(start), ...keys.slice(0, start)];
}
