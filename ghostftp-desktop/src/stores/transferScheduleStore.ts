import { create } from "zustand";
import { useTransfers } from "./transfersStore";
import { useUpdater } from "./updaterStore";
import { toast } from "./toastStore";
import { messageOf } from "@/lib/errors";
import { localDateInputValue, validClock, validDateInput, mostRecentOccurrence } from "@/lib/scheduleTime";

export type TransferScheduleMode = "off" | "once" | "daily" | "weekly";

interface TransferScheduleData {
  mode: TransferScheduleMode;
  date: string;
  time: string;
  transferId: string | null;
  armed: boolean;
  /** Epoch milliseconds of the scheduled occurrence most recently attempted. */
  lastRunAt: number;
}

interface TransferScheduleState extends TransferScheduleData {
  setMode: (mode: TransferScheduleMode) => void;
  setDate: (date: string) => void;
  setTime: (time: string) => void;
  setTarget: (transferId: string | null) => void;
  setArmed: (armed: boolean) => void;
  markRun: (scheduledAt: number) => void;
}

const STORAGE_KEY = "ghostftp.transferSchedule.v2";
let schedulePersistenceWarningShown = false;
// Svaka promjena rasporeda poništava dovršetak starije asinkrone operacije.
let scheduleRevision = 0;

const DEFAULTS: TransferScheduleData = {
  mode: "off",
  date: localDateInputValue(),
  time: "13:00",
  transferId: null,
  armed: false,
  lastRunAt: 0,
};

function loadSchedule(): TransferScheduleData {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      // One-time migration from the RC13 v1 scheduler shape.
      const legacy = localStorage.getItem("ghostftp.transferSchedule.v1");
      if (!legacy) return DEFAULTS;
      const parsed = JSON.parse(legacy) as Partial<TransferScheduleData>;
      const migrated = normalize(parsed);
      // Stari zapis brišemo tek nakon uspješnog spremanja novog.
      if (persistSchedule(migrated)) {
        try {
          localStorage.removeItem("ghostftp.transferSchedule.v1");
        } catch (error) {
          console.warn("Couldn\u0027t remove the migrated transfer schedule", error);
        }
      }
      return migrated;
    }
    return normalize(JSON.parse(raw) as Partial<TransferScheduleData>);
  } catch (error) {
    console.warn("Couldn't read the saved transfer schedule; using defaults", error);
    return DEFAULTS;
  }
}

function normalize(input: Partial<TransferScheduleData>): TransferScheduleData {
  const mode: TransferScheduleMode =
    input.mode === "once" ||
    input.mode === "daily" ||
    input.mode === "weekly" ||
    input.mode === "off"
      ? input.mode
      : "off";
  const date = validDateInput(input.date)
    ? input.date
    : localDateInputValue();
  const time = validClock(input.time) ? input.time : "13:00";
  const transferId =
    typeof input.transferId === "string" && input.transferId
      ? input.transferId
      : null;
  return {
    mode,
    date,
    time,
    transferId,
    armed: Boolean(input.armed && mode !== "off" && transferId),
    lastRunAt:
      typeof input.lastRunAt === "number" && Number.isFinite(input.lastRunAt)
        ? Math.max(0, input.lastRunAt)
        : 0,
  };
}

function persistSchedule(data: TransferScheduleData): boolean {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(data));
    schedulePersistenceWarningShown = false;
    return true;
  } catch (error) {
    console.warn("Couldn't persist the transfer schedule", error);
    if (!schedulePersistenceWarningShown) {
      schedulePersistenceWarningShown = true;
      toast.warning(
        "Transfer schedule is session-only",
        "Ghost FTP couldn't save this schedule, so it may be lost after restart."
      );
    }
    return false;
  }
}

function dataFromState(state: TransferScheduleState): TransferScheduleData {
  return {
    mode: state.mode,
    date: state.date,
    time: state.time,
    transferId: state.transferId,
    armed: state.armed,
    lastRunAt: state.lastRunAt,
  };
}

function update(
  set: (partial: Partial<TransferScheduleState>) => void,
  get: () => TransferScheduleState,
  patch: Partial<TransferScheduleData>
) {
  const current = dataFromState(get());
  const next = normalize({ ...current, ...patch });
  scheduleRevision++;
  persistSchedule(next);
  set(next);
}

export const useTransferSchedule = create<TransferScheduleState>((set, get) => ({
  ...loadSchedule(),
  setMode: (mode) =>
    update(set, get, mode === "off" ? { mode, armed: false } : { mode, lastRunAt: Date.now() }),
  setDate: (date) => update(set, get, { date, lastRunAt: Date.now() }),
  setTime: (time) => update(set, get, { time, lastRunAt: Date.now() }),
  setTarget: (transferId) =>
    update(set, get, {
      transferId,
      armed: transferId ? get().armed : false,
      lastRunAt: Date.now(),
    }),
  setArmed: (armed) =>
    update(
      set,
      get,
      armed
        ? { armed: true, lastRunAt: Date.now() }
        : { armed: false }
    ),
  markRun: (scheduledAt) => update(set, get, { lastRunAt: scheduledAt }),
}));

let tickBusy = false;

async function runScheduleTick() {
  if (tickBusy) return;
  // Do not consume a due occurrence while an update is being installed or
  // awaits restart. Retry on the next normal tick instead.
  const updateStatus = useUpdater.getState().status;
  if (updateStatus === "downloading" || updateStatus === "ready" || updateStatus === "recoveryRequired") return;
  const schedule = dataFromState(useTransferSchedule.getState());
  const revision = scheduleRevision;
  if (
    !schedule.armed ||
    schedule.mode === "off" ||
    !schedule.transferId
  ) {
    return;
  }

  const transfers = useTransfers.getState();
  if (!transfers.initialized) return;

  const target = transfers.byId[schedule.transferId];
  if (!target) {
    useTransferSchedule.getState().setArmed(false);
    toast.warning(
      "Transfer schedule disabled",
      "The saved transfer no longer exists. Choose a transfer and set the schedule again."
    );
    return;
  }

  const due = mostRecentOccurrence(schedule, new Date());
  if (!due || due.getTime() > Date.now() || due.getTime() <= schedule.lastRunAt) {
    return;
  }

  // Never duplicate a transfer that is already queued/running/paused. Treat
  // this occurrence as satisfied and wait for the next recurrence.
  if (
    target.status === "queued" ||
    target.status === "transferring" ||
    target.status === "paused"
  ) {
    useTransferSchedule.getState().markRun(due.getTime());
    if (schedule.mode === "once") {
      useTransferSchedule.getState().setArmed(false);
    }
    return;
  }

  tickBusy = true;
  try {
    await transfers.retry(schedule.transferId);
    toast.success(
      "Scheduled transfer started",
      "The saved transfer retry is running."
    );
  } catch (error) {
    toast.error("Scheduled transfer failed to start", messageOf(error));
  } finally {
    // Mark the occurrence even on failure so a broken/stale transfer id cannot
    // hammer the native backend every few seconds.
    try {
      // Korisnik je tijekom retry IPC-a mogao promijeniti ili ponovno aktivirati
      // raspored. Stari posao ne smije potrošiti ili deaktivirati novi raspored.
      if (scheduleRevision === revision) {
        useTransferSchedule.getState().markRun(due.getTime());
        if (schedule.mode === "once") {
          useTransferSchedule.getState().setArmed(false);
        }
      }
    } finally {
      tickBusy = false;
    }
  }
}

/**
 * Keep schedules alive independently of the Transfer Center screen. This means
 * switching back to File Manager, Preferences or About does not cancel a timer.
 * The schedule is local-only and never creates fake transfer rows or activity.
 */
export function initTransferScheduler() {
  const runSafely = () =>
    void runScheduleTick().catch((error) =>
      console.error("Unexpected transfer scheduler failure", messageOf(error))
    );
  // Use the normal low-overhead poll while the app is running, but do not
  // wait up to another interval after laptop wake, restored connectivity or
  // returning to a previously suspended native WebView.
  // lastRunAt + tickBusy prevent duplicate retries from coincident events.
  const onVisible = () => {
    if (document.visibilityState === "visible") runSafely();
  };
  runSafely();
  const timer = window.setInterval(runSafely, 10_000);
  document.addEventListener("visibilitychange", onVisible);
  window.addEventListener("focus", runSafely);
  window.addEventListener("online", runSafely);
  window.addEventListener("pageshow", runSafely);

  return () => {
    window.clearInterval(timer);
    document.removeEventListener("visibilitychange", onVisible);
    window.removeEventListener("focus", runSafely);
    window.removeEventListener("online", runSafely);
    window.removeEventListener("pageshow", runSafely);
  };
}
