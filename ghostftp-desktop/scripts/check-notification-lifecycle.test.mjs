// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const raw = readFileSync(new URL("../src/lib/notifications.ts", import.meta.url), "utf8");
const begin = raw.indexOf("type Permission =");
assert.ok(begin >= 0);
const harness = `
export const h = {
  sent: [], routes: [], transfers: [], edits: [], sync: [], actions: [],
  focused: false, pairs: [], permission: Promise.resolve(true), focusCalls: 0,
  settings: { enabled: true, unfocusedOnly: false }, closes: 0,
};
const register = list => cb => { list.push(cb); return Promise.resolve(() => h.closes++); };
const onTransferEvent = register(h.transfers), onEditError = register(h.edits);
const onAction = cb => { h.actions.push(cb); return Promise.resolve({ unregister: async () => { h.closes++; } }); };
const useSettings = { getState: () => ({ notifications: h.settings }) };
const useSync = {
  getState: () => ({ pairs: h.pairs }),
  subscribe: cb => { h.sync.push(cb); return () => h.closes++; },
};
const useLayout = { getState: () => ({ openDialog: route => h.routes.push(route) }) };
const getCurrentWindow = () => ({
  isFocused: () => Promise.resolve(h.focused),
  setFocus: async () => { h.focusCalls++; },
});
const isPermissionGranted = () => h.permission;
const requestPermission = async () => "granted";
const sendNotification = toast => h.sent.push(toast);
const redactSensitiveText = value => String(value);
const tr = value => value;
export const resetPermission = () => { permission = "unknown"; };
`;
const { outputText, diagnostics } = ts.transpileModule(harness + raw.slice(begin), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const { h, initNotifications, resetPermission } = await import(
  "data:text/javascript;base64," + Buffer.from(outputText).toString("base64")
);
const tick = () => new Promise(resolve => setImmediate(resolve));
function reset() {
  for (const list of [h.sent, h.routes, h.transfers, h.edits, h.sync, h.actions]) list.length = 0;
  Object.assign(h, { focused: false, pairs: [], permission: Promise.resolve(true),
    focusCalls: 0, settings: { enabled: true, unfocusedOnly: false }, closes: 0 });
  resetPermission();
}
function transfer(kind, id, status) {
  h.transfers.at(-1)(kind, { id, status });
}
test("batch reports actual done, skipped, canceled and failed outcomes only once", async () => {
  reset();
  const close = initNotifications();
  for (const id of ["a","b","c","d"]) transfer("added", id, "queued");
  transfer("done", "a", "done");
  transfer("done", "b", "skipped");
  transfer("updated", "c", "canceled");
  transfer("error", "d", "error");
  transfer("updated", "d", "error");
  await tick();
  assert.deepEqual(h.sent, [{ title: "Transfers", body: "Done: 1 · Failed: 1 · Skipped: 1 · Canceled: 1" }]);
  close();
});
test("disposed and disabled notifications cannot send after a native permission await", async () => {
  for (const mode of ["dispose","disable"]) {
    reset();
    let grant;
    h.permission = new Promise(resolve => { grant = resolve; });
    const close = initNotifications();
    h.edits[0]({ remotePath: "/a.txt", message: "failed" });
    if (mode === "dispose") close();
    else h.settings.enabled = false;
    grant(true);
    await tick();
    assert.deepEqual(h.sent, []);
    close();
    await tick();
    assert.equal(h.closes, 4);
  }
});
test("removing a sync pair clears its previous error state", async () => {
  reset();
  h.pairs = [{ id: "pair", state: "error", name: "Folder" }];
  const close = initNotifications();
  h.sync[0]({ pairs: [] });
  h.sync[0]({ pairs: h.pairs });
  await tick();
  assert.equal(h.sent.length, 1);
  assert.equal(h.sent[0].title, "Folder sync error");
  close();
});
test("disposed notification action cannot focus or route a new mount", async () => {
  reset();
  const close = initNotifications();
  transfer("added", "a", "queued");
  transfer("done", "a", "done");
  await tick();
  const old = h.actions[0];
  close();
  const next = initNotifications();
  old();
  assert.equal(h.focusCalls, 0);
  assert.deepEqual(h.routes, []);
  next();
  await tick();
});
test("unfocused-only preference suppresses focused-window notifications", async () => {
  reset();
  h.settings.unfocusedOnly = true;
  h.focused = true;
  const close = initNotifications();
  h.edits[0]({ remotePath: "/a.txt", message: "failed" });
  await tick();
  assert.deepEqual(h.sent, []);
  close();
});
