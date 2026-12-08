// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const raw = readFileSync(new URL("../src/lib/previewSlots.ts", import.meta.url), "utf8");
const { outputText, diagnostics } = ts.transpileModule(raw, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const { PreviewSlots } = await import(
  "data:text/javascript;base64," + Buffer.from(outputText).toString("base64")
);

test("idle connections leave no retained gates after 10000 sessions", async () => {
  const slots = new PreviewSlots(4);
  for (let i = 0; i < 10000; i++) {
    const release = await slots.acquire(String(i));
    release();
  }
  assert.equal(slots.sessionCount, 0);
});

test("queued abort cannot dispatch and double release cannot split the gate", async () => {
  const slots = new PreviewSlots(1);
  const release = await slots.acquire("session");
  const ac = new AbortController();
  const canceled = slots.acquire("session", ac.signal);
  const rejected = assert.rejects(canceled, { name: "AbortError" });
  ac.abort();
  await rejected;
  const next = slots.acquire("session");
  release();
  release();
  const finish = await next;
  assert.equal(slots.sessionCount, 1);
  finish();
  assert.equal(slots.sessionCount, 0);
});

test("already aborted requests do not create gates", async () => {
  const slots = new PreviewSlots(4);
  const ac = new AbortController();
  ac.abort();
  await assert.rejects(slots.acquire("session", ac.signal), { name: "AbortError" });
  assert.equal(slots.sessionCount, 0);
});
