// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const raw = readFileSync(new URL("../src/stores/terminalsStore.ts", import.meta.url), "utf8");
const begin = raw.indexOf("export type SplitDir");
assert.ok(begin >= 0);
const harness = `
let state;
let sequence = 0;
const crypto = { randomUUID: () => "id-" + (++sequence) };
const create = initializer => {
  const get = () => state;
  const set = patch => { state = { ...state, ...(typeof patch === "function" ? patch(state) : patch) }; };
  state = initializer(set, get);
  return { getState: get };
};
export const disposed = [];
const disposePane = id => disposed.push(id);
`;
const { outputText, diagnostics } = ts.transpileModule(harness + raw.slice(begin), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const { useTerminals, disposed, _tree } = await import(
  "data:text/javascript;base64," + Buffer.from(outputText).toString("base64")
);
const state = () => useTerminals.getState();
function reset() {
  for (const tab of state().tabs) state().closeTab(tab.id);
  disposed.length = 0;
}
const tab = id => state().tabs.find(t => t.id === id);

test("foreign pane close cannot close a single-pane tab", () => {
  reset();
  const a = state().openTab("a"), b = state().openTab("b");
  state().closePane(a.id, b.activePaneId);
  assert.equal(state().tabs.length, 2);
  assert.deepEqual(disposed, []);
});

test("foreign pane close cannot dispose another tab's PTY from a split tab", () => {
  reset();
  const a = state().openTab("a"), b = state().openTab("b");
  state().splitActivePane(a.id, "row");
  const before = tab(a.id).root;
  state().closePane(a.id, b.activePaneId);
  assert.equal(tab(a.id).root, before);
  assert.deepEqual(disposed, []);
});

test("delayed close of an already removed pane preserves the last live pane", () => {
  reset();
  const a = state().openTab("a");
  state().splitActivePane(a.id, "row");
  const removed = tab(a.id).activePaneId;
  state().closePane(a.id, removed);
  state().closePane(a.id, removed);
  assert.deepEqual(disposed, [removed]);
  assert.equal(tab(a.id).root.kind, "leaf");
  assert.equal(tab(a.id).activePaneId, a.activePaneId);
  state().closePane(a.id, a.activePaneId);
  assert.deepEqual(disposed, [removed, a.activePaneId]);
  assert.equal(state().tabs.length, 0);
});

test("foreign focus cannot corrupt the active pane or subsequent split", () => {
  reset();
  const a = state().openTab("a"), b = state().openTab("b");
  state().setPaneActive(a.id, b.activePaneId);
  state().splitActivePane(a.id, "col");
  const current = tab(a.id);
  const leaves = _tree.leafIds(current.root);
  assert.equal(leaves.length, 2);
  assert.ok(leaves.includes(a.activePaneId));
  assert.ok(leaves.includes(current.activePaneId));
  assert.ok(!leaves.includes(b.activePaneId));
});

test("stale tab activation cannot replace the current valid tab", () => {
  reset();
  const a = state().openTab("a"), b = state().openTab("a");
  state().closeTab(a.id);
  state().setActive(a.id);
  assert.equal(state().activeId, b.id);
});

test("non-finite drag ratios never corrupt layout; finite ratios remain bounded", () => {
  reset();
  const a = state().openTab("a");
  state().splitActivePane(a.id, "row");
  const split = tab(a.id).root.id;
  for (const ratio of [NaN, Infinity, -Infinity]) {
    state().setSplitRatio(a.id, split, ratio);
    assert.equal(tab(a.id).root.ratio, 0.5);
  }
  state().setSplitRatio(a.id, split, 3);
  assert.equal(tab(a.id).root.ratio, 0.9);
  state().setSplitRatio(a.id, split, -3);
  assert.equal(tab(a.id).root.ratio, 0.1);
});

test("disconnect disposes only the session's owned panes", () => {
  reset();
  const a = state().openTab("a"), b = state().openTab("b");
  state().splitActivePane(a.id, "row");
  const expected = _tree.leafIds(tab(a.id).root);
  state().dropSessionTabs("a");
  assert.deepEqual(disposed, expected);
  assert.equal(state().tabs.length, 1);
  assert.equal(state().activeId, b.id);
});

test("terminal open uses a fresh correlation ID and preserves early exit", () => {
  const registry = readFileSync(new URL("../src/lib/terminalRegistry.ts", import.meta.url), "utf8");
  const ipc = readFileSync(new URL("../src/lib/ipc.ts", import.meta.url), "utf8");
  assert.match(registry, /const requestId = crypto.randomUUID\(\)/);
  assert.equal((registry.match(/!entry.disposed && e.requestId === requestId/g) ?? []).length, 2);
  assert.match(registry, /await ipc.openTerminal\(sessionId, term.cols \|\| 80, term.rows \|\| 24, requestId\)/);
  assert.match(registry, /if \(entry.state.status === "exited"\) return;\s*entry.terminalId = id;\s*setState\(\{ status: "ready" \}\)/);
  assert.match(ipc, /invoke<string>\("open_terminal", \{ sessionId, cols, rows, requestId \}\)/);
});
