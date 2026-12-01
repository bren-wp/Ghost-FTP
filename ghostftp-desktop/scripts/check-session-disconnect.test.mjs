// Ghost FTP by Brendigo
// Izvršava stvarni store uz kontrolirane IPC odgovore, bez mrežnih vjerodajnica.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const source = readFileSync(new URL("../src/stores/connectionsStore.ts", import.meta.url), "utf8");
const begin = source.indexOf("let desiredBridgeSession");
assert.ok(begin >= 0);
const harness = `
let state;
const create = initializer => {
  const get = () => state;
  const set = change => { state = { ...state, ...(typeof change === "function" ? change(state) : change) }; };
  state = initializer(set, get);
  return { getState: get, setState: set };
};
const calls = { disconnect: [], health: [], connect: [], terminal: [], info: [], errors: [] };
let close, probe;
const ipc = {
  disconnect: sid => { calls.disconnect.push(sid); return close.promise; },
  checkSessionHealth: sid => { calls.health.push(sid); return probe.promise; },
  connect: async id => { calls.connect.push(id); return "replacement"; },
  bridgeSetActiveSession: async () => {},
  listProfiles: async () => state.profiles,
};
const toast = { info: (...args) => calls.info.push(args), success: () => {} };
const toastError = (...args) => calls.errors.push(args);
const messageOf = String;
const redactSensitiveText = String;
const useTerminals = { getState: () => ({ dropSessionTabs: sid => calls.terminal.push(sid) }) };
function deferred() {
  let resolve, reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}
export function reset() {
  for (const key of Object.keys(calls)) calls[key].length = 0;
  close = deferred(); probe = deferred();
  useConnections.setState({
    profiles: [{ id: "p", name: "Site", protocol: "sftp" }],
    sessions: [{ sessionId: "s", profileId: "p", health: "healthy" }],
    activeSessionId: "s", activeProfileId: "p", connecting: false, error: null,
  });
  return { calls, close, probe, store: useConnections };
}
`;
const { outputText, diagnostics } = ts.transpileModule(harness + source.slice(begin), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const { reset } = await import("data:text/javascript;base64," + Buffer.from(outputText).toString("base64"));

test("repeated disconnect shares one IPC operation and suppresses health probes", async () => {
  const { calls, close, probe, store } = reset();
  const health = store.getState().checkHealth("s");
  const first = store.getState().disconnect("s");
  const second = store.getState().disconnect("s");
  assert.equal(first, second);
  assert.equal(await store.getState().checkHealth("s"), false);
  assert.deepEqual(calls.health, ["s"]);
  probe.resolve({ healthy: true });
  assert.equal(await health, false, "stale health response must not restore the closing session");
  assert.deepEqual(calls.disconnect, ["s"]);
  assert.equal(calls.info.length, 0);
  close.resolve();
  await Promise.all([first, second]);
  assert.deepEqual(calls.terminal, ["s"]);
  assert.equal(calls.info.length, 1);
  assert.equal(store.getState().activeSessionId, null);
});

test("rejected native disconnect does not announce a successful close", async () => {
  const { calls, close, store } = reset();
  const result = store.getState().disconnect("s");
  await Promise.resolve();
  close.reject(new Error("IPC rejected"));
  await result;
  assert.equal(calls.errors.length, 1);
  assert.equal(calls.info.length, 0);
  assert.deepEqual(store.getState().sessions, []);
});

test("connect requested during teardown waits and opens a fresh session", async () => {
  const { calls, close, probe, store } = reset();
  const disconnect = store.getState().disconnect("s");
  const reconnect = store.getState().connect("p");
  await Promise.resolve();
  assert.deepEqual(calls.connect, []);
  close.resolve();
  await disconnect;
  await reconnect;
  assert.deepEqual(calls.connect, ["p"]);
  assert.equal(store.getState().activeSessionId, "replacement");
  assert.deepEqual(calls.health, ["replacement"]);
  probe.resolve({ healthy: true });
  await Promise.resolve();
});
