import assert from "node:assert/strict";
import { test } from "node:test";
import { buildLadder, entriesFromEnv, expandKeys } from "./providers.js";

const groq = (apiKey = "g1", extra = {}) => ({ provider: "groq", model: null, apiKey, baseUrl: null, ...extra });
const gemini = (apiKey = "m1", extra = {}) => ({ provider: "gemini", model: null, apiKey, baseUrl: null, ...extra });
const names = (ladder) => ladder.map(({ model }) => model);

const OWNER_ORDER = [
  "openai/gpt-oss-120b",
  "gemini-3.8-flash",
  "gemini-3.5-flash-lite",
  "gemini-3.1-flash-lite",
  "openai/gpt-oss-20b",
  "gemini-3.7-flash",
  "gemini-3.6-flash",
  "gemini-3.5-flash",
  "gemma-4-26b-a4b-it",
];

test("Groq then Gemini reproduces the original ladder", () => {
  const ladder = buildLadder([groq(), gemini()]);
  assert.deepEqual(names(ladder), OWNER_ORDER);
  assert.equal(ladder[0].timeoutMs, 20_000);
  assert.deepEqual(
    ladder.map(({ id }) => id),
    ["groq", "gemini", "gemini", "gemini", "groq", "gemini", "gemini", "gemini", "gemini"],
  );
});

test("swapping the entries swaps who goes first at a shared slot", () => {
  const openai = { provider: "openai", model: null, apiKey: "k", baseUrl: null };
  assert.deepEqual(names(buildLadder([groq(), openai])).slice(0, 2), ["openai/gpt-oss-120b", "gpt-5.4-mini"]);
  assert.deepEqual(names(buildLadder([openai, groq()])).slice(0, 2), ["gpt-5.4-mini", "openai/gpt-oss-120b"]);
});

test("an explicit model is a single rung at slot zero", () => {
  const ladder = buildLadder([gemini(), groq("g1", { model: "llama-3.3-70b-versatile" })]);
  assert.deepEqual(names(ladder).slice(0, 2), ["llama-3.3-70b-versatile", "gemini-3.8-flash"]);
  assert.equal(ladder.filter(({ model }) => model === "llama-3.3-70b-versatile").length, 1);
  assert.equal(ladder.length, 1 + 7);
  assert.notEqual(ladder[1].id, "groq");
});

test("extra keys of the same provider join one group in list order", () => {
  const ladder = buildLadder([groq("a"), gemini("m"), groq("b"), groq("c"), groq("a")]);
  assert.deepEqual(names(ladder), OWNER_ORDER);
  assert.deepEqual(ladder[0].keys, ["a", "b", "c"]);
  assert.deepEqual(ladder[4].keys, ["a", "b", "c"]);
  assert.deepEqual(ladder[1].keys, ["m"]);
});

test("keys rotate by turn and keep the old cooling slot ids", () => {
  const [rung] = buildLadder([groq("a"), groq("b"), groq("c")]);
  assert.deepEqual(expandKeys(rung, 0).map(({ slot }) => slot), ["groq:0", "groq:1", "groq:2"]);
  assert.deepEqual(expandKeys(rung, 1).map(({ apiKey }) => apiKey), ["b", "c", "a"]);
  assert.deepEqual(expandKeys(rung, 4).map(({ slot }) => slot), ["groq:1", "groq:2", "groq:0"]);
});

test("providers that need a key are skipped without one", () => {
  assert.deepEqual(buildLadder([groq(null), gemini("")]), []);
  assert.deepEqual(names(buildLadder([groq(null), gemini("m")])).slice(0, 1), ["gemini-3.8-flash"]);
  assert.deepEqual(buildLadder([{ provider: "openai", model: null, apiKey: null, baseUrl: null }]), []);
});

test("ollama and lmstudio need no key and use their default addresses", () => {
  const [ollama] = buildLadder([{ provider: "ollama", model: null, apiKey: null, baseUrl: null }]);
  assert.equal(ollama.baseUrl, "http://localhost:11434/v1");
  assert.deepEqual(ollama.keys, [null]);
  assert.equal(ollama.model, null);
  const [lm] = buildLadder([{ provider: "lmstudio", model: "qwen", apiKey: null, baseUrl: "http://localhost:1234/v1/" }]);
  assert.equal(lm.baseUrl, "http://localhost:1234/v1");
  assert.equal(lm.model, "qwen");
});

test("custom needs a base URL and unknown providers are ignored", () => {
  assert.deepEqual(buildLadder([{ provider: "custom", model: "m", apiKey: "k", baseUrl: null }]), []);
  assert.equal(buildLadder([{ provider: "custom", model: "m", apiKey: null, baseUrl: "http://x/v1" }]).length, 1);
  assert.deepEqual(buildLadder([{ provider: "nope", model: null, apiKey: "k", baseUrl: null }]), []);
});

test("new providers use slots zero and four", () => {
  const ladder = buildLadder([groq(), gemini(), { provider: "openai", model: null, apiKey: "k", baseUrl: null }]);
  assert.equal(ladder[0].provider, "groq");
  assert.equal(ladder[1].provider, "openai");
  assert.equal(ladder.findIndex((rung) => rung.provider === "openai" && rung.model === "gpt-5.4-nano"), 6);
});

test("loads only keeps the strong Groq and Gemini rungs, in their own order", () => {
  const ladder = buildLadder([groq(), gemini(), { provider: "anthropic", model: null, apiKey: "k", baseUrl: null }], true);
  assert.deepEqual(names(ladder), [
    "openai/gpt-oss-120b",
    "claude-sonnet-5-5",
    "gemini-3.8-flash",
    "gemini-3.7-flash",
    "gemini-3.6-flash",
    "gemini-3.5-flash",
    "claude-haiku-5-5",
    "openai/gpt-oss-20b",
  ]);
  const groqGemini = buildLadder([groq(), gemini()], true);
  assert.deepEqual(names(groqGemini), [
    "openai/gpt-oss-120b",
    "gemini-3.8-flash",
    "gemini-3.7-flash",
    "gemini-3.6-flash",
    "gemini-3.5-flash",
    "openai/gpt-oss-20b",
  ]);
  const explicit = buildLadder([gemini("m", { model: "gemini-3.1-flash-lite" })], true);
  assert.deepEqual(names(explicit), ["gemini-3.1-flash-lite"]);
});

test("without SOLAR_HUB_AI_PROVIDERS the old variables give Groq, Gemini and the extra Groq keys", () => {
  const entries = entriesFromEnv({ GROQ_API_KEY: "a", GEMINI_API_KEY: "m", GROQ_EXTRA_API_KEYS: "b\n c \n\n" });
  const ladder = buildLadder(entries);
  assert.deepEqual(names(ladder), OWNER_ORDER);
  assert.deepEqual(ladder[0].keys, ["a", "b", "c"]);
  assert.deepEqual(ladder[1].keys, ["m"]);
});

test("an empty or missing variable falls back, a set one wins", () => {
  assert.deepEqual(buildLadder(entriesFromEnv({})), []);
  assert.deepEqual(names(buildLadder(entriesFromEnv({ SOLAR_HUB_AI_PROVIDERS: "[]", GEMINI_API_KEY: "m" }))).slice(0, 1), ["gemini-3.8-flash"]);
  const set = JSON.stringify([{ provider: "mistral", model: null, apiKey: "k", baseUrl: null }]);
  const ladder = buildLadder(entriesFromEnv({ SOLAR_HUB_AI_PROVIDERS: set, GROQ_API_KEY: "a" }));
  assert.deepEqual(names(ladder), ["mistral-small-latest", "mistral-medium-latest"]);
  assert.throws(() => entriesFromEnv({ SOLAR_HUB_AI_PROVIDERS: "{" }), /not valid JSON/);
  assert.throws(() => entriesFromEnv({ SOLAR_HUB_AI_PROVIDERS: "{}" }), /JSON array/);
});
