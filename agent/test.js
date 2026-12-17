import { askModel } from "./lib.js";
import { buildLadder, normalizeEntry } from "./providers.js";

const SCHEMA = { type: "object", properties: { ok: { type: "boolean" } }, required: ["ok"] };
const TIMEOUT_MS = 15_000;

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
  const raw = JSON.parse(await readStdin());
  const entry = normalizeEntry(raw);
  if (!entry) return { ok: false, message: "That provider is not recognised, or it needs a base URL." };
  const [rung] = buildLadder([entry]);
  if (!rung) return { ok: false, message: "This provider needs an API key." };
  const target = { provider: rung.provider, model: rung.model, baseUrl: rung.baseUrl, apiKey: rung.keys[0] };
  const startedAt = Date.now();
  try {
    const { result, model } = await askModel(
      target,
      { schema: SCHEMA, prompt: "Answer with ok set to true.", instructions: "You answer in JSON that matches the schema." },
      AbortSignal.timeout(TIMEOUT_MS),
    );
    return { ok: result?.ok === true, message: `${model} answered in ${Date.now() - startedAt} ms` };
  } catch (error) {
    const status = error.status ? `${error.status} ` : "";
    return { ok: false, message: scrub(`${status}${error.message ?? error.name}`, target.apiKey) };
  }
}

run()
  .catch((error) => ({ ok: false, message: scrub(error.message ?? error.name, null) }))
  .then((out) => {
    process.stdout.write(JSON.stringify(out));
    process.exit(0);
  });
