import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { authorized, findClip, findGroup, formatMessage } from "./lib.js";

test("only the exact token is accepted", () => {
  assert.equal(authorized("Bearer secret", "secret"), true);
  assert.equal(authorized("Bearer secreT", "secret"), false);
  assert.equal(authorized("Bearer secret-longer", "secret"), false);
  assert.equal(authorized(undefined, "secret"), false);
});

test("a title and body become a bold title, the detail and the time", () => {
  const text = formatMessage({ title: "Grid off", body: "Running on battery." }, new Date("2026-12-29T18:00:00Z"));
  assert.match(text, /^\*Grid off\*\nRunning on battery\.\n_.+_$/);
});

test("plain text is sent as is and an empty message is refused", () => {
  assert.equal(formatMessage({ text: " hello " }), "hello");
  assert.equal(formatMessage({ body: "no title" }), null);
});

test("the group is found by name, ignoring case", () => {
  const groups = { a: { id: "1@g.us", subject: "Family" }, b: { id: "2@g.us", subject: "Home Solar" } };
  assert.equal(findGroup(groups, " home solar "), "2@g.us");
  assert.equal(findGroup(groups, "nope"), null);
});

test("a clip is found by its alert name and only from the clips folder", () => {
  const dir = mkdtempSync(join(tmpdir(), "clips-"));
  writeFileSync(join(dir, "grid_off.ogg"), "x");
  writeFileSync(join(dir, "grid_on.mp3"), "x");
  assert.deepEqual(findClip([dir], "grid_off"), { path: join(dir, "grid_off.ogg"), mimetype: "audio/ogg; codecs=opus", ptt: true });
  assert.equal(findClip([dir], "grid_on").ptt, false);
  assert.equal(findClip([dir], "battery_low"), null);
  assert.equal(findClip([dir], "../grid_off"), null);
  assert.equal(findClip([dir], undefined), null);
});

test("your own clip wins over the built-in one", () => {
  const own = mkdtempSync(join(tmpdir(), "own-"));
  const builtIn = mkdtempSync(join(tmpdir(), "built-in-"));
  writeFileSync(join(own, "grid_off.mp3"), "x");
  writeFileSync(join(builtIn, "grid_off.ogg"), "x");
  writeFileSync(join(builtIn, "grid_on.ogg"), "x");
  assert.equal(findClip([own, builtIn], "grid_off").path, join(own, "grid_off.mp3"));
  assert.equal(findClip([own, builtIn], "grid_on").path, join(builtIn, "grid_on.ogg"));
});
