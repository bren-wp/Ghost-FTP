// Ghost FTP by Brendigo
import { create } from "zustand";
import { ipc } from "@/lib/ipc";
import { toast } from "./toastStore";
import { messageOf } from "@/lib/errors";
import { localDateInputValue, validClock, validDateInput, parseLocalOccurrence } from "@/lib/scheduleTime";

export type TransferScheduleMode = "off" | "once" | "daily" | "weekly";

export interface TransferScheduleData {
  mode: TransferScheduleMode;
  date: string;
  time: string;
  transferId: string | null;
  armed: boolean;
  lastRunAt: number;
  repeatCompleted: boolean;
}

export interface NativeScheduleRecord {
  id: string;
  config: TransferScheduleData;
  revision: number;
  outcome: string;
}

export interface NativeScheduleSnapshot {
  initialized: boolean;
  jobs: NativeScheduleRecord[];
}

interface TransferScheduleState extends TransferScheduleData {
  ready: boolean;
  saving: boolean;
  revision: number | null;
  jobId: string | null;
  jobs: NativeScheduleRecord[];
  selectJob: (id: string | null) => void;
  outcome: string | null;
  setMode: (mode: TransferScheduleMode) => void;
  setDate: (date: string) => void;
  setTime: (time: string) => void;
  arm: (transferId: string, repeatCompleted?: boolean) => Promise<void>;
  disarm: () => Promise<void>;
  remove: () => Promise<void>;
}

const STORAGE_KEY = "ghostftp.transferSchedule.v2";
const LEGACY_KEY = "ghostftp.transferSchedule.v1";
const defaults = (): TransferScheduleData => ({
  mode: "off", date: localDateInputValue(), time: "13:00",
  transferId: null, armed: false, lastRunAt: 0, repeatCompleted: false,
});

function parseLegacySchedule(input: unknown): TransferScheduleData {
  if (input === null || typeof input !== "object" || Array.isArray(input)) {
    throw new Error("Invalid legacy schedule record");
  }
  const record = input as Record<string, unknown>;
  const known = new Set(["mode", "date", "time", "transferId", "armed", "lastRunAt", "repeatCompleted"]);
  const { mode, date, time, transferId, armed, lastRunAt, repeatCompleted } = record;
  if (Object.keys(record).some(key => !known.has(key)) ||
      (mode !== "off" && mode !== "once" && mode !== "daily" && mode !== "weekly") ||
      !validDateInput(date) || !validClock(time) ||
      (transferId !== null && (typeof transferId !== "string" ||
        transferId.length === 0 || new TextEncoder().encode(transferId).length > 128)) ||
      typeof armed !== "boolean" ||
      (armed && (mode === "off" || transferId === null)) ||
      typeof lastRunAt !== "number" || !Number.isSafeInteger(lastRunAt) || lastRunAt < 0 ||
      (repeatCompleted !== undefined && typeof repeatCompleted !== "boolean")) {
    // Do not repair unknown fields or invalid values by silently replacing
    // them with defaults and deleting the only original copy.
    throw new Error("Invalid legacy schedule record");
  }
  return { mode, date, time, transferId, armed, lastRunAt, repeatCompleted: repeatCompleted === true };
}

function dataFromState(state: TransferScheduleState): TransferScheduleData {
  return {
    mode: state.mode, date: state.date, time: state.time,
    transferId: state.transferId, armed: state.armed, lastRunAt: state.lastRunAt,
    repeatCompleted: state.repeatCompleted,
  };
}

function adopt(record: NativeScheduleRecord, jobs?: NativeScheduleRecord[]) {
  const prior = useTransferSchedule.getState().jobs;
  useTransferSchedule.setState({
    ...record.config, repeatCompleted: record.config.repeatCompleted === true,
    jobId: record.id,
    jobs: jobs ?? [...prior.filter(job => job.id !== record.id), record],
    revision: record.revision, outcome: record.outcome, ready: true,
  });
}

let saveGeneration = 0;

// Uvoz samo kada nativni zapis još ne postoji; stari zapis ostaje netaknut
// dok SQLite spremanje nije potvrđeno.
async function initializeNativeSchedule() {
  const { initialized, jobs: current } = await ipc.transferScheduleGet();
  if (current.length) { adopt(current[0], current); return; }
  if (initialized) {
    useTransferSchedule.setState({ ...defaults(), ready: true, jobs: [], jobId: null, revision: null, outcome: null });
    return;
  }
  const preferred = localStorage.getItem(STORAGE_KEY);
  const sourceKey = preferred === null ? LEGACY_KEY : STORAGE_KEY;
  const raw = preferred ?? localStorage.getItem(LEGACY_KEY);
  if (raw === null) { useTransferSchedule.setState({ready: true}); return; }
  let config: TransferScheduleData;
  try {
    config = parseLegacySchedule(JSON.parse(raw));
  } catch {
    // Invalid legacy data must not prevent use of the healthy native scheduler.
    // Preserve both legacy keys verbatim; never arm or migrate an unknown record.
    useTransferSchedule.setState({
      ...defaults(), ready: true, jobs: [], jobId: null, revision: null, outcome: null,
    });
    toast.warning(
      "Previous transfer schedule could not be imported",
      "The original data was kept. Create a new schedule to continue.",
    );
    return;
  }
  // Nakon nadogradnje tražimo novu potvrdu prije bilo kojeg automatskog
  // prijenosa. Sačuvani cilj, datum, vrijeme i marker ostaju dostupni.
  const migrated = await ipc.transferScheduleSave({ ...config, armed: false }, null, null);
  adopt(migrated);
  try {
    // Only retire the exact imported snapshot. The other key may contain
    // different user data, and an awaited IPC write may overlap a legacy edit.
    if (localStorage.getItem(sourceKey) === raw) {
      localStorage.removeItem(sourceKey);
    }
  } catch (error) {
    console.warn("Could not remove migrated transfer schedule", messageOf(error));
  }
}

async function save(config: TransferScheduleData) {
  const state = useTransferSchedule.getState();
  if (!state.ready || state.saving || state.outcome === "claimed") return;
  saveGeneration++;
  useTransferSchedule.setState({saving: true});
  try {
    adopt(await ipc.transferScheduleSave(config, state.revision, state.jobId));
  } catch (error) {
    toast.error("Transfer schedule was not saved", messageOf(error));
    try {
      const { jobs: current } = await ipc.transferScheduleGet();
      const selected = current.find(job => job.id === state.jobId);
      if (selected) adopt(selected, current);
      else useTransferSchedule.setState({jobs: current});
    } catch (refreshError) {
      console.warn("Could not refresh the transfer schedule", messageOf(refreshError));
    }
  } finally {
    saveGeneration++;
    useTransferSchedule.setState({saving: false});
  }
}

export const useTransferSchedule = create<TransferScheduleState>((set, get) => ({
  ...defaults(), ready: false, saving: false, revision: null, outcome: null,
  jobId: null, jobs: [],
  selectJob: (id) => {
    if (get().saving) return;
    if (id === null) {
      set({...defaults(), jobId: null, revision: null, outcome: null});
      return;
    }
    const record = get().jobs.find(job => job.id === id);
    if (record) adopt(record, get().jobs);
  },
  setMode: (mode) => { if (!get().armed && !get().saving && get().outcome !== "claimed") set({mode}); },
  setDate: (date) => { if (!get().armed && !get().saving && get().outcome !== "claimed" && validDateInput(date)) set({date}); },
  setTime: (time) => { if (!get().armed && !get().saving && get().outcome !== "claimed" && validClock(time)) set({time}); },
  arm: async (transferId, repeatCompleted = false) => {
    const current = dataFromState(get());
    if (current.mode === "off") return;
    if (current.mode === "once") {
      const due = parseLocalOccurrence(current.date, current.time);
      if (!due || due.getTime() <= Date.now()) {
        toast.warning("Choose a future schedule", "Select a valid future date and time.");
        return;
      }
    }
    await save({...current, transferId, armed: true, lastRunAt: Date.now(), repeatCompleted});
  },
  disarm: async () => { await save({...dataFromState(get()), armed: false}); },
  remove: async () => {
    const state = get();
    if (!state.ready || state.saving || state.armed || state.outcome === "claimed" ||
      state.jobId === null || state.revision === null) return;
    saveGeneration++;
    set({ saving: true });
    try {
      const jobs = await ipc.transferScheduleDelete(state.jobId, state.revision);
      set({ ...defaults(), jobs, jobId: null, revision: null, outcome: null });
    } catch (error) {
      toast.error("Transfer schedule was not saved", messageOf(error));
    } finally {
      saveGeneration++;
      set({ saving: false });
    }
  },
}));

let initialization: Promise<void> | null = null;
let initializationFailureReported = false;

function ensureInitialization() {
  if (!initialization && !useTransferSchedule.getState().ready) {
    initialization = initializeNativeSchedule()
      .then(() => { initializationFailureReported = false; })
      .catch((error) => {
        if (!initializationFailureReported) {
          toast.error("Transfer schedule unavailable", messageOf(error));
          initializationFailureReported = true;
        }
      })
      .finally(() => { initialization = null; });
  }
}

export function initTransferScheduler() {
  let stopped = false;
  let polling = false;
  ensureInitialization();
  // Samo prikaz nativnog stanja; ovaj timer nikada ne pokreće prijenos.
  const refresh = async () => {
    if (stopped || polling || useTransferSchedule.getState().saving) return;
    // Privremeni kvar pri pokretanju ne smije trajno zaključati rasporede.
    if (!useTransferSchedule.getState().ready) {
      ensureInitialization();
      return;
    }
    polling = true;
    try {
      const generation = saveGeneration;
      const { jobs: records } = await ipc.transferScheduleGet();
      const state = useTransferSchedule.getState();
      if (stopped || state.saving || generation !== saveGeneration) return;
      const record = records.find(job => job.id === state.jobId);
      if (record && (state.revision === null || record.revision > state.revision)) {
        adopt(record, records);
      } else if (state.jobId !== null && !record) {
        useTransferSchedule.setState({ ...defaults(), jobs: records, jobId: null, revision: null, outcome: null });
      } else {
        useTransferSchedule.setState({jobs: records});
      }
    } catch (error) {
      console.warn("Could not refresh the transfer schedule", messageOf(error));
    } finally { polling = false; }
  };
  const timer = window.setInterval(() => void refresh(), 2_000);
  return () => { stopped = true; window.clearInterval(timer); };
}
