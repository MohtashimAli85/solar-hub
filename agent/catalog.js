const LIST_URLS = {
  gemini: "https://generativelanguage.googleapis.com/v1beta",
  anthropic: "https://api.anthropic.com/v1",
  openai: "https://api.openai.com/v1",
  groq: "https://api.groq.com/openai/v1",
  mistral: "https://api.mistral.ai/v1",
  deepseek: "https://api.deepseek.com",
  xai: "https://api.x.ai/v1",
};

const NOT_CHAT = /embed|whisper|tts|dall-e|moderation|image|transcribe|realtime|audio|rerank/i;

function headersFor({ provider, apiKey }) {
  if (provider === "gemini") return apiKey ? { "x-goog-api-key": apiKey } : {};
  if (provider === "anthropic") return { "x-api-key": apiKey ?? "", "anthropic-version": "2023-06-01" };
  return apiKey ? { Authorization: `Bearer ${apiKey}` } : {};
}

function urlFor({ provider, baseUrl }) {
  const root = baseUrl ?? LIST_URLS[provider];
  if (provider === "gemini") return `${root}/models?pageSize=1000`;
  if (provider === "anthropic") return `${root}/models?limit=1000`;
  return `${root}/models`;
}

function namesFrom(provider, body) {
  if (provider === "gemini") {
    return (body.models ?? [])
      .filter((model) => (model.supportedGenerationMethods ?? []).includes("generateContent"))
      .map((model) => String(model.name).replace(/^models\//, ""));
  }
  const names = (body.data ?? body.models ?? []).map((model) => String(model.id ?? model.name ?? model.model));
  return provider === "openai" ? names.filter((name) => !NOT_CHAT.test(name)) : names;
}

export async function listModels(entry, timeoutMs = 8_000) {
  const response = await fetch(urlFor(entry), {
    headers: headersFor(entry),
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (!response.ok) throw Object.assign(new Error(`The provider answered HTTP ${response.status}`), { status: response.status });
  const body = await response.json();
  return [...new Set(namesFrom(entry.provider, body).filter((name) => name && name !== "undefined"))].sort();
}
