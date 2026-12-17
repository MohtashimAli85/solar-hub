import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const out = join(root, "src-tauri", "agent-bundle");
const work = mkdtempSync(join(tmpdir(), "solar-hub-agent-"));
const deployed = join(work, "agent");

try {
  const deploy = spawnSync(
    "pnpm",
    ["--filter", "solar-hub-agent", "deploy", "--prod", "--config.node-linker=hoisted", deployed],
    { cwd: root, stdio: "inherit", shell: process.platform === "win32" },
  );
  if (deploy.status !== 0) {
    throw new Error("pnpm deploy of agent/ failed");
  }

  const modules = join(deployed, "node_modules");
  const keep = new Set();
  const visit = (name) => {
    const file = join(modules, name, "package.json");
    if (keep.has(name) || !existsSync(file)) return;
    keep.add(name);
    const meta = JSON.parse(readFileSync(file, "utf8"));
    const optionalPeers = meta.peerDependenciesMeta ?? {};
    [
      ...Object.keys(meta.dependencies ?? {}),
      ...Object.keys(meta.optionalDependencies ?? {}),
      ...Object.keys(meta.peerDependencies ?? {}).filter((peer) => !optionalPeers[peer]?.optional),
    ].forEach(visit);
  };
  const manifest = JSON.parse(readFileSync(join(deployed, "package.json"), "utf8"));
  Object.keys(manifest.dependencies ?? {}).forEach(visit);

  for (const entry of readdirSync(modules)) {
    if (entry.startsWith("@")) {
      for (const scoped of readdirSync(join(modules, entry))) {
        if (!keep.has(`${entry}/${scoped}`)) rmSync(join(modules, entry, scoped), { recursive: true, force: true });
      }
      if (readdirSync(join(modules, entry)).length === 0) rmSync(join(modules, entry), { recursive: true, force: true });
    } else if (!keep.has(entry)) {
      rmSync(join(modules, entry), { recursive: true, force: true });
    }
  }

  for (const entry of readdirSync(out)) {
    if (entry !== ".gitkeep") rmSync(join(out, entry), { recursive: true, force: true });
  }
  for (const entry of readdirSync(deployed)) {
    if (entry === "node_modules" || entry === "package.json" || (entry.endsWith(".js") && !entry.endsWith(".test.js"))) {
      cpSync(join(deployed, entry), join(out, entry), { recursive: true });
    }
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}
