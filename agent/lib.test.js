import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { isMainModule } from "./lib.js";

const dir = join(mkdtempSync(join(tmpdir(), "agent-")), "Solar Hub.app", "agent");
mkdirSync(dir, { recursive: true });
const script = join(dir, "sun.js");
writeFileSync(script, "");

test("matches a script inside a folder with a space", () => {
  assert.ok(pathToFileURL(script).href.includes("%20"));
  assert.equal(isMainModule(pathToFileURL(script).href, script), true);
});

test("matches through a symlink", () => {
  const link = join(dir, "link.js");
  symlinkSync(script, link);
  assert.equal(isMainModule(pathToFileURL(script).href, link), true);
});

test("rejects another script, a missing path and no entry", () => {
  const other = join(dir, "night.js");
  writeFileSync(other, "");
  assert.equal(isMainModule(pathToFileURL(script).href, other), false);
  assert.equal(isMainModule(pathToFileURL(script).href, join(dir, "missing.js")), false);
  assert.equal(isMainModule(pathToFileURL(script).href, undefined), false);
});
