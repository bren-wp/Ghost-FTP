import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";

const raw = readFileSync(new URL("../src/lib/scheduleTime.ts", import.meta.url), "utf8");
const { outputText, diagnostics } = ts.transpileModule(raw, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const { parseClock, validDateInput, parseLocalOccurrence, mostRecentOccurrence } =
  await import("data:text/javascript;base64," + Buffer.from(outputText).toString("base64"));

process.env.TZ = "Europe/Zagreb";
  test("reject invalid dates and invalid 24-hour clocks before arming", () => {
    for (const clock of ["24:00", "12:60", "2:30", "12:00:00", "", "99:99"]) assert.equal(parseClock(clock), null);
    assert.deepEqual(parseClock("02:30"), [2, 30]);
    assert.equal(validDateInput("2026-02-30"), false);
    assert.equal(validDateInput("2026-02-28"), true);
    assert.equal(parseLocalOccurrence("2026-03-29", "02:30"), null, "spring DST wall-clock gap must not roll to 03:30");
  });

  test("daily transfers never silently run at the wrong hour during DST gap", () => {
    const schedule = { mode: "daily", date: "2026-03-01", time: "02:30" };
    const due = mostRecentOccurrence(schedule, new Date("2026-03-29T04:00:00+02:00"));
    assert.equal(due?.getDate(), 28);
    assert.equal(due?.getHours(), 2);
    assert.equal(due?.getMinutes(), 30);
  });

  test("weekly transfers skip nonexistent DST clock without shifting to 03:30", () => {
    const schedule = { mode: "weekly", date: "2026-03-01", time: "02:30" };
    const due = mostRecentOccurrence(schedule, new Date("2026-03-29T04:00:00+02:00"));
    assert.equal(due?.getDate(), 22);
    assert.equal(due?.getHours(), 2);
  });

  test("once schedule fires at the exact anchor, not before", () => {
    const schedule = { mode: "once", date: "2026-11-09", time: "13:00" };
    assert.equal(mostRecentOccurrence(schedule, new Date("2026-11-09T12:59:00+01:00")), null);
    assert.equal(mostRecentOccurrence(schedule, new Date("2026-11-09T13:00:00+01:00"))?.getTime(),
      new Date("2026-11-09T13:00:00+01:00").getTime());
  });

  test("fall DST repeats select one stable occurrence for lastRunAt deduplication", () => {
    const schedule = { mode: "daily", date: "2026-10-01", time: "02:30" };
    const first = mostRecentOccurrence(schedule, new Date("2026-10-25T02:45:00+02:00"));
    const second = mostRecentOccurrence(schedule, new Date("2026-10-25T02:45:00+01:00"));
    assert.equal(first?.getTime(), second?.getTime());
  });

test("daily recurring schedule survives a DST-gap start date without shifting its clock", () => {
  const schedule = { mode: "daily", date: "2026-03-29", time: "02:30" };
  assert.equal(
    mostRecentOccurrence(schedule, new Date("2026-03-29T04:00:00+02:00")),
    null,
    "the nonexistent start-day hour must be skipped"
  );
  assert.equal(
    mostRecentOccurrence(schedule, new Date("2026-03-30T02:29:00+02:00")),
    null,
    "the first valid daily occurrence must not run early"
  );
  assert.equal(
    mostRecentOccurrence(schedule, new Date("2026-03-30T03:00:00+02:00"))?.getTime(),
    new Date("2026-03-30T02:30:00+02:00").getTime(),
    "the following day's valid local 02:30 must execute normally"
  );
});

test("weekly recurring schedule survives a DST-gap start date without changing weekday", () => {
  const schedule = { mode: "weekly", date: "2026-03-29", time: "02:30" };
  assert.equal(
    mostRecentOccurrence(schedule, new Date("2026-04-04T23:59:00+02:00")),
    null,
    "no valid Sunday occurrence has elapsed before the first Sunday after the gap"
  );
  assert.equal(
    mostRecentOccurrence(schedule, new Date("2026-04-05T03:00:00+02:00"))?.getTime(),
    new Date("2026-04-05T02:30:00+02:00").getTime(),
    "the next Sunday must run at the exact valid 02:30"
  );
});

test("one-shot DST-gap dates remain rejected, never rewritten into a later transfer", () => {
  const schedule = { mode: "once", date: "2026-03-29", time: "02:30" };
  assert.equal(
    mostRecentOccurrence(schedule, new Date("2026-04-05T03:00:00+02:00")),
    null
  );
});

test("a missed schedule remains due after laptop sleep without generating a second occurrence", () => {
  const schedule = { mode: "daily", date: "2026-11-01", time: "13:00" };
  const wake = new Date("2026-11-10T17:00:00+01:00");
  const due = mostRecentOccurrence(schedule, wake);
  assert.equal(due?.toISOString(), new Date("2026-11-10T13:00:00+01:00").toISOString());
  const lastRunAt = due?.getTime() ?? 0;
  assert.ok(lastRunAt > 0);
  assert.equal(mostRecentOccurrence(schedule, wake)?.getTime(), lastRunAt,
    "multiple resume/focus/online events must resolve to the same deduplication key");
});

test("native-window wake triggers check transfers and remove every event listener on unmount", () => {
  const store = readFileSync(new URL("../src/stores/transferScheduleStore.ts", import.meta.url), "utf8");
  for (const [target, event] of [
    ["document", "visibilitychange"],
    ["window", "focus"],
    ["window", "online"],
    ["window", "pageshow"],
  ]) {
    assert.ok(store.includes(target + '.addEventListener("' + event + '"'),
      "wake listener missing: " + event);
    assert.ok(store.includes(target + '.removeEventListener("' + event + '"'),
      "unmount leak: wake listener not removed: " + event);
  }
  assert.ok(store.includes('document.visibilityState === "visible"'));
  assert.ok(store.includes("const timer = window.setInterval(runSafely, 10_000)"));
  assert.ok(store.includes("window.clearInterval(timer)"));
  assert.ok(store.includes("if (tickBusy) return"), "duplicate concurrent retries must be blocked");
  assert.ok(store.includes('if (updateStatus === "downloading" || updateStatus === "ready" || updateStatus === "recoveryRequired") return'), "due schedules must defer during update installation and restart");
  assert.ok(store.includes("due.getTime() <= schedule.lastRunAt"), "each occurrence is handled once");
});


// Pokrećemo stvarni scheduler store uz kontrolirani IPC i lokalnu pohranu.
const storeSource = readFileSync(new URL("../src/stores/transferScheduleStore.ts", import.meta.url), "utf8");
const storeBegin = storeSource.indexOf("export type TransferScheduleMode");
assert.ok(storeBegin >= 0);
const schedulerHarness = `
let state;
const create = initializer => {
  const get = () => state;
  const set = patch => { state = { ...state, ...patch }; };
  state = initializer(set, get);
  return { getState: get, setState: set };
};
const persisted = new Map();
let failWrite = false;
let failRemove = false;
const localStorage = {
  getItem: key => persisted.get(key) ?? null,
  setItem: (key, value) => { if (failWrite) throw Error("quota"); persisted.set(key, value); },
  removeItem: key => { if (failRemove) throw Error("cleanup"); persisted.delete(key); },
};
export function seedMigration({writeFails=false, removeFails=false} = {}) {
  persisted.clear();
  persisted.set("ghostftp.transferSchedule.v1", JSON.stringify({
    mode:"daily", date:"2026-01-01", time:"13:00", transferId:"old", armed:true, lastRunAt:123,
  }));
  failWrite = writeFails;
  failRemove = removeFails;
  return { persisted, retryWrite: () => {failWrite = false;}, clear: () => {persisted.clear(); failWrite=false; failRemove=false;} };
}
const toast = { warning: () => {}, success: () => {}, error: () => {} };
const messageOf = String;
const useUpdater = { getState: () => ({ status: "idle" }) };
let retry;
const calls = [];
const useTransfers = { getState: () => ({
  initialized: true, byId: { old: {status: "done"}, fresh: {status: "done"} },
  retry: id => { calls.push(id); return retry.promise; },
}) };
export function resetScheduler() {
  calls.length = 0;
  let resolve, reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  retry = {promise, resolve, reject};
  useTransferSchedule.setState({
    mode: "once", date: "2000-01-01", time: "12:00",
    transferId: "old", armed: true, lastRunAt: 0,
  });
  return { store: useTransferSchedule, calls, retry };
}
`;
const schedulerModule = ts.transpileModule(raw + "\n" + schedulerHarness + "\n" + storeSource.slice(storeBegin) + "\nexport { runScheduleTick, loadSchedule };", {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(schedulerModule.diagnostics ?? [], []);
const { resetScheduler, runScheduleTick, loadSchedule, seedMigration } = await import(
  "data:text/javascript;base64," + Buffer.from(schedulerModule.outputText).toString("base64")
);

test("old one-shot retry completion cannot disarm or consume an edited schedule", async () => {
  const {store, calls, retry} = resetScheduler();
  const running = runScheduleTick();
  assert.deepEqual(calls, ["old"]);
  store.getState().setTarget("fresh");
  store.getState().setArmed(true);
  const marker = store.getState().lastRunAt;
  retry.resolve();
  await running;
  assert.equal(store.getState().transferId, "fresh");
  assert.equal(store.getState().armed, true);
  assert.equal(store.getState().lastRunAt, marker);
});

test("old failed retry cannot overwrite a user's disarm and rearm", async () => {
  const {store, retry} = resetScheduler();
  const running = runScheduleTick();
  store.getState().setArmed(false);
  store.getState().setArmed(true);
  const marker = store.getState().lastRunAt;
  retry.reject(new Error("network unavailable"));
  await running;
  assert.equal(store.getState().armed, true);
  assert.equal(store.getState().lastRunAt, marker);
});

test("unchanged one-shot schedule still consumes the occurrence once", async () => {
  const {store, calls, retry} = resetScheduler();
  const running = runScheduleTick();
  await runScheduleTick();
  assert.deepEqual(calls, ["old"]);
  retry.resolve();
  await running;
  assert.equal(store.getState().armed, false);
  assert.ok(store.getState().lastRunAt > 0);
  await runScheduleTick();
  assert.deepEqual(calls, ["old"]);
});

test("failed migration write preserves the legacy schedule for the next startup", () => {
  const {persisted, retryWrite, clear} = seedMigration({writeFails:true});
  try {
    assert.equal(loadSchedule().transferId, "old");
    assert.ok(persisted.has("ghostftp.transferSchedule.v1"));
    assert.equal(persisted.has("ghostftp.transferSchedule.v2"), false);
    retryWrite();
    assert.equal(loadSchedule().lastRunAt, 123);
    assert.ok(persisted.has("ghostftp.transferSchedule.v2"));
    assert.equal(persisted.has("ghostftp.transferSchedule.v1"), false);
  } finally {clear();}
});

test("cleanup failure after migration does not replace the loaded schedule with defaults", () => {
  const {persisted, clear} = seedMigration({removeFails:true});
  try {
    assert.equal(loadSchedule().armed, true);
    assert.ok(persisted.has("ghostftp.transferSchedule.v1"));
    assert.ok(persisted.has("ghostftp.transferSchedule.v2"));
    assert.equal(loadSchedule().transferId, "old");
  } finally {clear();}
});
