// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const raw = readFileSync(new URL("../src/stores/searchStore.ts", import.meta.url), "utf8");
const begin = raw.indexOf("function splitGlobs");
assert.ok(begin >= 0);
const harness = `
let state;
const create = initializer => {
  const get = () => state;
  const set = patch => { state = { ...state, ...(typeof patch === "function" ? patch(state) : patch) }; };
  state = initializer(set, get);
  return { getState: get };
};
const LOCAL_SESSION = "local";
export const calls = [], errors = [], listeners = [];
export const pending = { listen: [], start: [], result: [], cancel: [] };
export function deferred(name) {
  let resolve, reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  pending[name].push(promise);
  return { resolve, reject };
}
function take(name) {
  const p = pending[name].shift();
  if (!p) throw Error("Unexpected " + name);
  return p;
}
const onSearchEvent = async callback => {
  const item = { callback, closed: false };
  listeners.push(item);
  if (pending.listen.length) await take("listen");
  return () => { item.closed = true; };
};
const ipc = {
  searchStart: (session, root, query) => { calls.push(["start", session, root, query]); return take("start"); },
  searchResult: id => { calls.push(["result", id]); return take("result"); },
  searchCancel: id => { calls.push(["cancel", id]); return take("cancel"); },
  searchForget: async id => { calls.push(["forget", id]); },
};
const messageOf = error => String(error.message ?? error);
const toastError = (...args) => errors.push(args);
`;
const { outputText, diagnostics } = ts.transpileModule(harness + raw.slice(begin), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const { useSearch, calls, errors, listeners, deferred } = await import(
  "data:text/javascript;base64," + Buffer.from(outputText).toString("base64")
);
const state = () => useSearch.getState();
const tick = () => new Promise(resolve => setImmediate(resolve));
function open(root = "/a") {
  state().close();
  calls.length = errors.length = 0;
  state().openFor("local", root);
  state().setPattern("file");
}
const snapshot = (id, status, hits) => ({
  id, state: status, strategy: "generic", filesScanned: 1,
  hitCount: hits?.length ?? 0, truncated: false, ...(hits ? { hits } : {}),
});

test("close while listener registration is pending prevents native start", async () => {
  open();
  const registration = deferred("listen");
  const run = state().run();
  state().close();
  registration.resolve();
  await run;
  assert.equal(listeners.at(-1).closed, true);
  assert.deepEqual(calls, []);
  assert.equal(state().open, false);
});

test("close during native start forgets the late run", async () => {
  open();
  const start = deferred("start");
  const run = state().run();
  await tick();
  state().close();
  start.resolve("old");
  await run;
  assert.deepEqual(calls.at(-1), ["forget", "old"]);
  assert.equal(state().searchId, null);
  assert.equal(state().state, null);
});

test("cancel before native ID is returned abandons the run", async () => {
  open();
  const start = deferred("start");
  const run = state().run();
  await tick();
  await state().cancel();
  assert.equal(state().state, "canceled");
  start.resolve("canceled");
  await run;
  assert.deepEqual(calls.at(-1), ["forget", "canceled"]);
  assert.equal(state().searchId, null);
});

test("reopening forgets existing native search and ignores its late snapshot", async () => {
  open();
  const start = deferred("start");
  const result = deferred("result");
  const run = state().run();
  await tick();
  start.resolve("old");
  await tick();
  state().openFor("remote", "/new");
  result.resolve(snapshot("old", "done", [{ path: "/old" }]));
  await run;
  assert.deepEqual(calls.at(-1), ["forget", "old"]);
  assert.equal(state().root, "/new");
  assert.deepEqual(state().hits, []);
  assert.equal(state().state, null);
});

test("done event retrieves authoritative hits, ignoring late streamed batches", async () => {
  open();
  const start = deferred("start");
  const initial = deferred("result");
  const run = state().run();
  await tick();
  start.resolve("active");
  await tick();
  initial.resolve(snapshot("active", "searching"));
  await run;
  const listener = listeners.at(-1);
  const complete = deferred("result");
  listener.callback("done", snapshot("active", "done"));
  listener.callback("hit", { id: "active", hits: [{ path: "/late" }] });
  complete.resolve(snapshot("active", "done", [{ path: "/actual" }]));
  await tick();
  assert.deepEqual(calls.at(-1), ["result", "active"]);
  assert.deepEqual(state().hits, [{ path: "/actual" }]);
  assert.equal(state().state, "done");
});

test("listener rejection is visible and a retry is possible", async () => {
  open();
  const registration = deferred("listen");
  const run = state().run();
  registration.reject(Error("listener unavailable"));
  await run;
  assert.equal(state().state, "error");
  assert.equal(errors.length, 1);
  const start = deferred("start");
  const result = deferred("result");
  const retry = state().run();
  await tick();
  start.resolve("retry");
  await tick();
  result.resolve(snapshot("retry", "done", []));
  await retry;
  assert.equal(state().state, "done");
});

test("duplicate run is ignored while registration is pending", async () => {
  open();
  const registration = deferred("listen");
  const start = deferred("start");
  const result = deferred("result");
  const run = state().run();
  await state().run();
  registration.resolve();
  await tick();
  start.resolve("once");
  await tick();
  result.resolve(snapshot("once", "done", []));
  await run;
  assert.equal(calls.filter(c => c[0] === "start").length, 1);
});
