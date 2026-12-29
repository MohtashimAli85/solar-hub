import test from "node:test";
import assert from "node:assert/strict";
import { authorized, findGroup, formatMessage } from "./lib.js";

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
