// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";
const raw = readFileSync(new URL("../packages/file-ui/src/lib/deleteBatch.ts", import.meta.url), "utf8");
const {outputText, diagnostics} = ts.transpileModule(raw, {
  compilerOptions: {module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022},
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const {deleteBatch} = await import("data:text/javascript;base64," + Buffer.from(outputText).toString("base64"));
test("sequential successful delete records every completion", async () => {
  const calls = [];
  assert.deepEqual(await deleteBatch(["a","b","c"], async item => {calls.push(item);}, () => true), {deleted:3});
  assert.deepEqual(calls, ["a","b","c"]);
});
test("partial failure stops immediately and preserves the true count", async () => {
  const calls = [];
  const denied = new Error("denied");
  const result = await deleteBatch(["a","b","c"], async item => {calls.push(item); if(item==="b") throw denied;}, () => true);
  assert.deepEqual(result, {deleted:1, failure:{error:denied}});
  assert.deepEqual(calls, ["a","b"]);
});
test("session change during delete prevents dispatch of remaining items", async () => {
  let current = true;
  const calls = [];
  const result = await deleteBatch(["a","b"], async item => {calls.push(item); current=false;}, () => current);
  assert.equal(result.deleted, 1);
  assert.match(result.failure.error.message, /location changed/);
  assert.deepEqual(calls, ["a"]);
});
test("stale session before the operation performs no deletion", async () => {
  const result = await deleteBatch(["a"], async () => assert.fail("stale dispatch"), () => false);
  assert.equal(result.deleted, 0);
  assert.ok(result.failure);
});
