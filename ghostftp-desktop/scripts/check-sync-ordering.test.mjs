// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const raw = readFileSync(new URL("../src/stores/syncStore.ts", import.meta.url), "utf8");
const begin = raw.indexOf("interface SyncStoreState");
assert.ok(begin >= 0);
const harness = `
let state;
const create = initializer => {
  const get = () => state;
  const set = patch => { state = { ...state, ...patch }; };
  state = initializer(set, get);
  return { getState: get };
};
const calls = [];
const errors = [];
let listener;
let unlistenCount = 0;
const responses = [];
const command = (name, ...args) => {
  calls.push([name, ...args]);
  const response = responses.shift();
  if (!response) throw Error("Unexpected command: " + name);
  return response.promise;
};
const ipc = {
  folderSyncList: () => command("list"),
  folderSyncUpsert: pair => command("upsert", pair.id),
  folderSyncRemove: id => command("remove", id),
  folderSyncSetEnabled: (id, enabled) => command("enabled", id, enabled),
  folderSyncSyncNow: id => command("sync", id),
};
const toast = { success: () => {} };
const toastError = (...args) => errors.push(args);
const onFolderSyncChanged = async callback => {
  listener = callback;
  return () => { listener = undefined; unlistenCount++; };
};
export const event = () => listener?.();
export const unlistened = () => unlistenCount;
export { calls, errors };
export function deferred() {
  let resolve, reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  responses.push({ promise });
  return { resolve, reject };
}
`;
const { outputText, diagnostics } = ts.transpileModule(harness + raw.slice(begin), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const { useSync, deferred, calls, errors, event, unlistened } = await import(
  "data:text/javascript;base64," + Buffer.from(outputText).toString("base64")
);
const tick = () => new Promise(resolve => setImmediate(resolve));

test("refresh cannot overtake the remove operation or restore removed pairs", async () => {
  const old = deferred();
  const removed = deferred();
  const current = deferred();
  const first = useSync.getState().refresh();
  const removal = useSync.getState().remove("a");
  await tick();
  const after = useSync.getState().refresh();
  assert.deepEqual(calls.splice(0), [["list"]]);
  old.resolve([{id: "a"}]);
  await first;
  await tick();
  assert.deepEqual(calls.splice(0), [["remove", "a"]]);
  removed.resolve([]);
  await removal;
  await tick();
  assert.deepEqual(calls.splice(0), [["list"]]);
  current.resolve([]);
  await after;
  assert.deepEqual(useSync.getState().pairs, []);
});

test("concurrent changes to different pairs are serialized and survive rejection", async () => {
  const failed = deferred();
  const next = deferred();
  const mutation = useSync.getState().upsert({id:"a", name:"A"});
  const run = useSync.getState().syncNow("b");
  await tick();
  assert.deepEqual(calls.splice(0), [["upsert", "a"]]);
  const rejected = assert.rejects(mutation, /network/);
  failed.reject(Error("network"));
  await rejected;
  await tick();
  assert.deepEqual(calls.splice(0), [["sync", "b"]]);
  next.resolve([{id:"b", state:"running"}]);
  await run;
  assert.equal(useSync.getState().pairs[0].state, "running");
});

test("startup subscribes before list and events coalesce without losing later changes", async () => {
  const initial = deferred();
  const newer = deferred();
  const init = useSync.getState().init();
  await tick();
  assert.deepEqual(calls.splice(0), [["list"]]);
  event();
  event();
  initial.resolve([{id:"b", state:"running"}]);
  const cleanup = await init;
  await tick();
  assert.deepEqual(calls.splice(0), [["list"]]);
  newer.resolve([{id:"b", state:"idle"}]);
  await tick();
  assert.equal(useSync.getState().pairs[0].state, "idle");
  cleanup();
  assert.equal(unlistened(), 1);
  event();
  await tick();
  assert.deepEqual(calls, []);
});

test("failed toggle propagates and refreshes the actual native state", async () => {
  const rejectedResponse = deferred();
  const recovery = deferred();
  const toggle = useSync.getState().setEnabled("b", false);
  await tick();
  assert.deepEqual(calls.splice(0), [["enabled", "b", false]]);
  const rejected = assert.rejects(toggle, /denied/);
  rejectedResponse.reject(Error("denied"));
  await rejected;
  await tick();
  assert.deepEqual(calls.splice(0), [["list"]]);
  recovery.resolve([{id:"b", enabled:true}]);
  await tick();
  assert.equal(useSync.getState().pairs[0].enabled, true);
  assert.deepEqual(errors, []);
});

test("refreshes on opposite sides of a queued mutation never coalesce", async () => {
  const before = deferred();
  const changed = deferred();
  const after = deferred();
  const first = useSync.getState().refresh();
  const mutation = useSync.getState().remove("b");
  const second = useSync.getState().refresh();
  assert.notEqual(first, second);
  await tick();
  assert.deepEqual(calls.splice(0), [["list"]]);
  before.resolve([{id:"b"}]);
  await first;
  await tick();
  assert.deepEqual(calls.splice(0), [["remove", "b"]]);
  changed.resolve([]);
  await mutation;
  await tick();
  assert.deepEqual(calls.splice(0), [["list"]]);
  after.resolve([{id:"new"}]);
  await second;
  assert.deepEqual(useSync.getState().pairs, [{id:"new"}]);
});

test("manual sync dialog locks dismissal and plan inputs during IPC", () => {
  const source = readFileSync(new URL("../src/components/SyncDialog.tsx", import.meta.url), "utf8");
  assert.match(source, /if \(!requestInFlight.current\) onClose\(\)/);
  assert.match(source, /useDialog\(panelRef, \{ onClose: closeIfIdle \}\)/);
  assert.equal((source.match(/onClick=\{closeIfIdle\}/g) ?? []).length, 2);
  assert.equal((source.match(/if \(!requestInFlight.current\) \{\s*set(?:Direction|Strategy)\(/g) ?? []).length, 4);
  assert.match(source, /await ipc.syncExecute\(sessionId, currentPlan\);\s*onClose\(\)/);
});
test("on-demand eviction shares the pair mutation gate", () => {
  const source = readFileSync(new URL("../src/components/SyncSettings.tsx", import.meta.url), "utf8");
  const begin = source.indexOf("const freeUpSpace = async");
  const end = source.indexOf("return (", begin);
  const action = source.slice(begin, end);
  assert.match(action, /if \(mutationInFlight.current\) return;\s*mutationInFlight.current = true;/);
  assert.match(action, /await ipc.virtualFsFreeUpSpace\(pair.id\)/);
  assert.match(action, /finally \{\s*mutationInFlight.current = false;/);
});
