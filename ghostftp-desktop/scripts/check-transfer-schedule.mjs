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

test("native scheduler owns transfer dispatch and durable occurrence admission", () => {
  const native = readFileSync(new URL("../src-tauri/src/transfer_scheduler.rs", import.meta.url), "utf8");
  const frontend = readFileSync(new URL("../src/stores/transferScheduleStore.ts", import.meta.url), "utf8");
  assert.ok(native.includes("background_admission()"));
  const claim = native.indexOf("write_record(&state.db, Some(previous_revision), &record)");
  const retry = native.indexOf(".scheduled_retry(&id, app, &state.sessions, session_id)");
  const repeat = native.indexOf(".scheduled_repeat(&id, app, &state.sessions, session_id)");
  assert.ok(claim >= 0 && retry > claim && repeat > claim);
  assert.ok(!native.includes("crate::commands::transfer_retry"));
  assert.ok(native.includes("validate_scheduled_retry"));
  assert.ok(native.includes("finish_admission(&mut record, result.is_ok())"));
  assert.ok(native.includes("Some(claimed_revision)"));
  assert.ok(native.includes("duplicate scheduled transfer"));
  assert.ok(native.includes("StoredSchedules::Single"));
  assert.ok(native.includes("validate_scheduled_repeat"));
  assert.ok(native.includes("scheduled_repeat(&id, app, &state.sessions, session_id)"));
  assert.ok(native.includes("bound_session"));
  assert.ok(frontend.includes("ipc.transferScheduleGet()"));
  assert.ok(!frontend.includes("transfers.retry("));
});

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
let native = [];
let nativeInitialized = false;
let failWrite = false;
let failRemove = false;
let duringWrite = null;
const localStorage = {
  getItem: key => persisted.get(key) ?? null,
  removeItem: key => { if (failRemove) throw Error("cleanup"); persisted.delete(key); },
};
let notices = 0;
const toast = { warning: () => {}, error: () => { notices++; } };
let intervalCallback;
const window = {
  setInterval: callback => { intervalCallback = callback; return 1; },
  clearInterval: () => { intervalCallback = undefined; },
};
export const schedulerTick = () => intervalCallback?.();
export const notificationCount = () => notices;
const messageOf = String;
const ipc = {
  transferScheduleGet: async () => ({ initialized: nativeInitialized, jobs: native }),
  transferScheduleDelete: async (jobId, revision) => {
    const previous = native.find(job => job.id === jobId);
    if (!previous || previous.revision !== revision || previous.config.armed || previous.outcome === "claimed") throw Error("unsafe deletion");
    native = native.filter(job => job.id !== jobId);
    return native;
  },
  transferScheduleSave: async (config, revision, jobId) => {
    if (failWrite) throw Error("quota");
    const callback = duringWrite;
    duringWrite = null;
    callback?.();
    const previous = native.find(job => job.id === jobId);
    if ((previous?.revision ?? null) !== revision) throw Error("stale revision");
    if (native.some(job => job.id !== jobId && job.config.transferId === config.transferId)) throw Error("duplicate target");
    const saved = { id: jobId ?? "job-" + native.length, config, revision: (revision ?? 0) + 1, outcome: "saved" };
    native = [...native.filter(job => job.id !== saved.id), saved];
    nativeInitialized = true;
    return saved;
  },
};
export function seedMigration({writeFails=false, removeFails=false} = {}) {
  persisted.clear();
  native = [];
  nativeInitialized = false;
  persisted.set("ghostftp.transferSchedule.v1", JSON.stringify({
    mode:"daily", date:"2026-01-01", time:"13:00", transferId:"old", armed:true, lastRunAt:123,
  }));
  failWrite = writeFails;
  failRemove = removeFails;
  duringWrite = null;
  notices = 0;
  useTransferSchedule.setState({ ready: false, revision: null, saving: false, jobs: [], jobId: null });
  return { persisted, retryWrite: () => {failWrite = false;}, getNative: () => native[0] ?? null, getJobs: () => native,
    onNextWrite: callback => { duringWrite = callback; } };
}
`;
const schedulerModule = ts.transpileModule(raw + "\n" + schedulerHarness + "\n" + storeSource.slice(storeBegin) + "\nexport { initializeNativeSchedule };", {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(schedulerModule.diagnostics ?? [], []);
const {seedMigration, initializeNativeSchedule, useTransferSchedule, initTransferScheduler, schedulerTick, notificationCount} = await import(
  "data:text/javascript;base64," + Buffer.from(schedulerModule.outputText).toString("base64")
);

test("failed migration write preserves legacy data and retry commits it before cleanup", async () => {
  const {persisted, retryWrite, getNative} = seedMigration({writeFails:true});
  await assert.rejects(initializeNativeSchedule());
  assert.ok(persisted.has("ghostftp.transferSchedule.v1"));
  assert.equal(getNative(), null);
  retryWrite();
  await initializeNativeSchedule();
  assert.equal(getNative().config.lastRunAt, 123);
  assert.equal(getNative().config.armed, false);
  assert.equal(persisted.has("ghostftp.transferSchedule.v1"), false);
});

test("cleanup failure preserves the committed native record and loaded target", async () => {
  const {persisted, getNative} = seedMigration({removeFails:true});
  await initializeNativeSchedule();
  assert.ok(persisted.has("ghostftp.transferSchedule.v1"));
  assert.equal(getNative().config.transferId, "old");
  assert.equal(useTransferSchedule.getState().transferId, "old");
});

test("native state wins over leftover legacy data", async () => {
  const {persisted, getNative} = seedMigration({removeFails:true});
  await initializeNativeSchedule();
  const prior = getNative();
  persisted.set("ghostftp.transferSchedule.v1", '{"transferId":"stale"}');
  await initializeNativeSchedule();
  assert.equal(getNative(), prior);
  assert.equal(useTransferSchedule.getState().transferId, "old");
});

test("creating and cancelling a second job preserves the first independent schedule", async () => {
  const { getJobs } = seedMigration();
  await initializeNativeSchedule();
  const firstId = getJobs()[0].id;
  useTransferSchedule.getState().selectJob(null);
  useTransferSchedule.getState().setMode("daily");
  await useTransferSchedule.getState().arm("second");
  assert.equal(getJobs().length, 2);
  assert.equal(getJobs().find(job => job.id === firstId).config.transferId, "old");
  assert.equal(useTransferSchedule.getState().armed, true);
  await useTransferSchedule.getState().disarm();
  assert.equal(getJobs().find(job => job.config.transferId === "second").config.armed, false);
  useTransferSchedule.getState().selectJob(firstId);
  assert.equal(useTransferSchedule.getState().transferId, "old");
});

test("initialization retries transient migration failure without repeated notifications", async () => {
  const {persisted, retryWrite, getNative} = seedMigration({writeFails:true});
  const settle = () => new Promise(resolve => setImmediate(resolve));
  const stop = initTransferScheduler();
  try {
    await settle();
    assert.equal(useTransferSchedule.getState().ready, false);
    assert.ok(persisted.has("ghostftp.transferSchedule.v1"));
    assert.equal(notificationCount(), 1);
    schedulerTick();
    await settle();
    assert.equal(notificationCount(), 1, "persistent errors must not flood notifications");
    retryWrite();
    schedulerTick();
    await settle();
    assert.equal(useTransferSchedule.getState().ready, true);
    assert.equal(getNative().config.transferId, "old");
    assert.equal(getNative().config.armed, false);
    assert.equal(persisted.has("ghostftp.transferSchedule.v1"), false);
  } finally { stop(); }
});

test("delete only inactive jobs and never resurrect a leftover migrated schedule", async () => {
  const { persisted, getJobs } = seedMigration({removeFails:true});
  await initializeNativeSchedule();
  const firstId = getJobs()[0].id;
  useTransferSchedule.getState().selectJob(null);
  useTransferSchedule.getState().setMode("daily");
  await useTransferSchedule.getState().arm("second");
  await useTransferSchedule.getState().remove();
  assert.equal(getJobs().length, 2, "active schedule must not be deleted");
  await useTransferSchedule.getState().disarm();
  await useTransferSchedule.getState().remove();
  assert.equal(getJobs().length, 1);
  assert.equal(getJobs()[0].id, firstId);
  useTransferSchedule.getState().selectJob(firstId);
  await useTransferSchedule.getState().remove();
  assert.equal(getJobs().length, 0);
  assert.ok(persisted.has("ghostftp.transferSchedule.v1"));
  await initializeNativeSchedule();
  assert.equal(getJobs().length, 0, "persisted empty snapshot must suppress legacy migration");
  assert.equal(useTransferSchedule.getState().jobId, null);
});

test("unresolved admission cannot be modified or removed by frontend actions", async () => {
  const { getJobs } = seedMigration();
  await initializeNativeSchedule();
  const original = getJobs()[0];
  useTransferSchedule.setState({ outcome: "claimed", armed: false });
  useTransferSchedule.getState().setMode("weekly");
  assert.equal(useTransferSchedule.getState().mode, original.config.mode);
  await useTransferSchedule.getState().arm("another");
  await useTransferSchedule.getState().disarm();
  await useTransferSchedule.getState().remove();
  assert.equal(getJobs()[0], original);
  assert.equal(getJobs().length, 1);
});


test("invalid legacy records preserve original data without blocking manual scheduling", async () => {
  for (const raw of ["", "{broken", "null", "[]", "42", '"invalid"', "{}",
    '{"mode":"daily","date":"2026-02-30","time":"13:00","transferId":"old","armed":true,"lastRunAt":123}',
    '{"mode":"daily","date":"2026-01-01","time":"13:00","transferId":"old","armed":true,"lastRunAt":123,"extra":"preserve me"}',
    '{"mode":"daily","date":"2026-01-01","time":"13:00","transferId":"old","armed":"false","lastRunAt":123}',
    '{"mode":"daily","date":"2026-01-01","time":"13:00","transferId":"old","armed":true,"lastRunAt":-1}',
    '{"mode":"daily","date":"2026-01-01","time":"13:00","transferId":"old","armed":true,"lastRunAt":123,"repeatCompleted":"yes"}']) {
    const { persisted, getNative, getJobs } = seedMigration();
    const previous = persisted.get("ghostftp.transferSchedule.v1");
    persisted.set("ghostftp.transferSchedule.v2", raw);
    await initializeNativeSchedule();
    assert.equal(useTransferSchedule.getState().ready, true);
    assert.equal(useTransferSchedule.getState().armed, false);
    assert.equal(useTransferSchedule.getState().jobId, null);
    assert.equal(getNative(), null, "invalid data must never create a native job");
    assert.equal(persisted.get("ghostftp.transferSchedule.v2"), raw);
    assert.equal(persisted.get("ghostftp.transferSchedule.v1"), previous);
    useTransferSchedule.getState().setMode("daily");
    await useTransferSchedule.getState().arm("explicit-new-target");
    assert.equal(getJobs().length, 1);
    assert.equal(getNative().config.transferId, "explicit-new-target");
    assert.equal(persisted.get("ghostftp.transferSchedule.v2"), raw);
    await initializeNativeSchedule();
    assert.equal(getJobs().length, 1, "native state must take precedence");
  }
});

test("migration never deletes a distinct non-imported legacy snapshot", async () => {
  const { persisted, getNative } = seedMigration();
  const original = persisted.get("ghostftp.transferSchedule.v1");
  const preferred = JSON.stringify({ ...JSON.parse(original), transferId: "preferred" });
  persisted.set("ghostftp.transferSchedule.v2", preferred);
  await initializeNativeSchedule();
  assert.equal(getNative().config.transferId, "preferred");
  assert.equal(getNative().config.armed, false);
  assert.equal(persisted.has("ghostftp.transferSchedule.v2"), false);
  assert.equal(persisted.get("ghostftp.transferSchedule.v1"), original);
  await initializeNativeSchedule();
  assert.equal(getNative().config.transferId, "preferred");
  assert.equal(persisted.get("ghostftp.transferSchedule.v1"), original);
});

test("migration preserves a source snapshot changed during the native save", async () => {
  const { persisted, getNative, onNextWrite } = seedMigration();
  const changed = JSON.stringify({
    ...JSON.parse(persisted.get("ghostftp.transferSchedule.v1")),
    transferId: "new-legacy-target",
  });
  onNextWrite(() => persisted.set("ghostftp.transferSchedule.v1", changed));
  await initializeNativeSchedule();
  assert.equal(getNative().config.transferId, "old");
  assert.equal(getNative().config.armed, false);
  assert.equal(persisted.get("ghostftp.transferSchedule.v1"), changed);
});

test("migration preserves the saved repeat preference without arming execution", async () => {
  const { persisted, getNative } = seedMigration();
  const original = JSON.parse(persisted.get("ghostftp.transferSchedule.v1"));
  persisted.set("ghostftp.transferSchedule.v2", JSON.stringify({ ...original, repeatCompleted: true }));
  await initializeNativeSchedule();
  assert.equal(getNative().config.repeatCompleted, true);
  assert.equal(getNative().config.armed, false);
  assert.equal(getNative().config.lastRunAt, original.lastRunAt);
  assert.equal(persisted.has("ghostftp.transferSchedule.v2"), false);
});
