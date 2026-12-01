import { create } from "zustand";
import { ipc, onFolderSyncChanged } from "@/lib/ipc";
import { toast } from "./toastStore";
import { toastError } from "@/lib/errors";
import type { PairView, SyncPair } from "@/lib/types";

interface SyncStoreState {
  pairs: PairView[];
  loaded: boolean;

  init: () => Promise<() => void>;
  refresh: () => Promise<void>;
  upsert: (pair: SyncPair) => Promise<void>;
  remove: (id: string) => Promise<void>;
  setEnabled: (id: string, enabled: boolean) => Promise<void>;
  syncNow: (id: string) => Promise<void>;
}

// All commands return complete snapshots, not individual pair patches.
// Apply reads and mutations in request order; a rejected operation must not
// block subsequent work. Coalesce only refreshes that have not started yet.
let syncTail: Promise<void> = Promise.resolve();
let queuedRefresh: Promise<void> | null = null;

function enqueueSync<T>(operation: () => Promise<T>): Promise<T> {
  const result = syncTail.then(operation);
  syncTail = result.then(() => undefined, () => undefined);
  return result;
}

function enqueueMutation(operation: () => Promise<void>): Promise<void> {
  // A refresh requested after this mutation belongs after it, not to an
  // earlier queued read. Only adjacent, not-yet-started reads may coalesce.
  queuedRefresh = null;
  return enqueueSync(operation);
}

export const useSync = create<SyncStoreState>((set, get) => ({
  pairs: [],
  loaded: false,

  init: async () => {
    // Subscribe before reading the initial snapshot so events that arrive
    // during startup cannot be missed. Refresh again after a remount.
    const un = await onFolderSyncChanged(() => {
      void get().refresh();
    });
    try {
      await get().refresh();
      return un;
    } catch (error) {
      un();
      throw error;
    }
  },

  refresh: () => {
    if (queuedRefresh) return queuedRefresh;
    const pending = enqueueSync(async () => {
      if (queuedRefresh === pending) queuedRefresh = null;
      try {
        set({ pairs: await ipc.folderSyncList(), loaded: true });
      } catch (error) {
        if (!get().loaded) {
          toastError(error, "Couldn't load Sync & Backup");
        } else {
          toastError(error, "Couldn't refresh Sync & Backup");
        }
      }
    });
    queuedRefresh = pending;
    return pending;
  },

  upsert: (pair) => enqueueMutation(async () => {
    const pairs = await ipc.folderSyncUpsert(pair);
    set({ pairs, loaded: true });
    toast.success(pair.id ? "Sync pair updated" : "Sync pair created", pair.name);
  }),

  remove: (id) => enqueueMutation(async () => {
    set({ pairs: await ipc.folderSyncRemove(id), loaded: true });
  }),

  setEnabled: async (id, enabled) => {
    try {
      await enqueueMutation(async () => {
        set({ pairs: await ipc.folderSyncSetEnabled(id, enabled), loaded: true });
      });
    } catch (error) {
      void get().refresh();
      throw error;
    }
  },

  syncNow: (id) => enqueueMutation(async () => {
    set({ pairs: await ipc.folderSyncSyncNow(id), loaded: true });
  }),
}));
