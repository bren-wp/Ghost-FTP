// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const source = readFileSync(new URL("../src/lib/downloadDestination.ts", import.meta.url), "utf8");
const {outputText, diagnostics} = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const {resolveDownloadDestination} = await import("data:text/javascript;base64," + Buffer.from(outputText).toString("base64"));

test("temporary native path failure is retryable without restarting the file manager", async () => {
  const cache = {current: null};
  const errors = [];
  let calls = 0;
  const resolve = async () => {
    if (++calls === 1) throw Error("temporary OS path failure");
    return "/home/user/Downloads";
  };
  assert.equal(await resolveDownloadDestination("", cache, resolve, e => errors.push(e)), null);
  assert.equal(cache.current, null);
  assert.equal(await resolveDownloadDestination("", cache, resolve, e => errors.push(e)), "/home/user/Downloads");
  assert.equal(await resolveDownloadDestination("", cache, resolve, e => errors.push(e)), "/home/user/Downloads");
  assert.equal(calls, 2);
  assert.equal(errors.length, 1);
});

test("configured folder overrides the native cached folder and empty resolution is not cached", async () => {
  const cache = {current: null};
  let calls = 0;
  const resolve = async () => ++calls === 1 ? "" : "/Downloads";
  const report = () => assert.fail("unexpected resolution error");
  assert.equal(await resolveDownloadDestination("/custom", cache, resolve, report), "/custom");
  assert.equal(calls, 0);
  assert.equal(await resolveDownloadDestination("", cache, resolve, report), null);
  assert.equal(cache.current, null);
  assert.equal(await resolveDownloadDestination("", cache, resolve, report), "/Downloads");
  assert.equal(await resolveDownloadDestination("/custom", cache, resolve, report), "/custom");
  assert.equal(calls, 2);
});
