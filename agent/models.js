import { listModels } from "./catalog.js";
import { normalizeEntry } from "./providers.js";

async function readStdin() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  return Buffer.concat(chunks).toString("utf8");
}

function scrub(text, apiKey) {
  const trimmed = String(text).replace(/\s+/g, " ").trim().slice(0, 240);
  return apiKey ? trimmed.split(apiKey).join("***") : trimmed;
}

async function run() {
  const entry = normalizeEntry(JSON.parse(await readStdin()));
  if (!entry) return { ok: false, models: [], message: "That provider is not recognised, or it needs a base URL." };
  try {
    const models = await listModels(entry);
    return { ok: true, models, message: models.length === 0 ? "The provider lists no models." : `${models.length} models found` };
  } catch (error) {
    const reason = error.name === "TimeoutError" ? "The provider did not answer in time" : (error.message ?? error.name);
    return { ok: false, models: [], message: scrub(reason, entry.apiKey) };
  }
}

run()
  .catch((error) => ({ ok: false, models: [], message: scrub(error.message ?? error.name, null) }))
  .then((out) => {
    process.stdout.write(JSON.stringify(out));
    process.exit(0);
  });
