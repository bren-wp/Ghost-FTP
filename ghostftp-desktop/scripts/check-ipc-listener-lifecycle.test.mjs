// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const raw = readFileSync(new URL("../src/lib/ipc.ts", import.meta.url), "utf8");
const begin = raw.indexOf("async function collectEventListeners(");
const end = raw.indexOf("export async function onTransferQueue(", begin);
assert.ok(begin >= 0 && end > begin);
const harness = `
export const registrations = [];
export const listen = (name, callback) => {
  let resolve, reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  const entry = { name, callback, resolve, reject, closes: 0 };
  entry.close = () => { entry.closes++; if (entry.failClose) throw Error("unlisten failed"); };
  registrations.push(entry);
  return promise;
};
`;
const { outputText, diagnostics } = ts.transpileModule(harness + raw.slice(begin, end), {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const api = await import("data:text/javascript;base64," + Buffer.from(outputText).toString("base64"));
const { registrations } = api;

for (const [name, count] of [
  ["onDiskScanEvent", 4], ["onDiffEvent", 4], ["onDedupeEvent", 4],
  ["onSearchEvent", 5], ["onTransferEvent", 5],
]) {
  test(name + " rolls back partial registration including late successes", async () => {
    registrations.length = 0;
    const pending = api[name](() => {});
    assert.equal(registrations.length, count);
    const rejected = assert.rejects(pending, /registration failed/);
    registrations[0].reject(Error("registration failed"));
    await Promise.resolve();
    for (const entry of registrations.slice(1)) entry.resolve(entry.close);
    await rejected;
    assert.deepEqual(registrations.map(e => e.closes), [0, ...Array(count - 1).fill(1)]);
  });

  test(name + " cleanup is idempotent and attempts every listener despite exceptions", async () => {
    registrations.length = 0;
    const events = [];
    const pending = api[name]((kind, payload) => events.push([kind, payload]));
    for (const entry of registrations) entry.resolve(entry.close);
    const close = await pending;
    const first = registrations[0];
    first.callback({ payload: "payload" });
    assert.deepEqual(events, [[first.name.split("://")[1], "payload"]]);
    first.failClose = true;
    assert.throws(close, /release event listeners/);
    close();
    assert.deepEqual(registrations.map(e => e.closes), Array(count).fill(1));
  });
}

test("registration rollback reports cleanup failure while still releasing remaining listeners", async () => {
  registrations.length = 0;
  const pending = api.onTransferEvent(() => {});
  const rejected = assert.rejects(pending, /register and release event listeners/);
  registrations[0].reject(Error("registration failed"));
  registrations[1].failClose = true;
  for (const entry of registrations.slice(1)) entry.resolve(entry.close);
  await rejected;
  assert.deepEqual(registrations.map(e => e.closes), [0, 1, 1, 1, 1]);
});
