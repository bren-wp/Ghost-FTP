import { create } from "zustand";
import { ipc, onSearchEvent } from "@/lib/ipc";
import { messageOf, toastError } from "@/lib/errors";
import { LOCAL_SESSION } from "@ghostftp/file-ui";
import type {
  SearchHit,
  SearchHitBatch,
  SearchKind,
  SearchProgress,
  SearchQuery,
  SearchRunState,
  SearchSnapshot,
  SearchStrategy,
  SessionId,
} from "@/lib/types";

/** Split a raw "*.rs, *.toml" glob field into a trimmed, non-empty list. */
function splitGlobs(raw: string): string[] {
  return raw
    .split(/[,\s]+/)
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

interface SearchStoreState {
  /** Whether the search overlay is open. */
  open: boolean;
  searchId: string | null;

  /** Where to search: the connection + root directory (side is fixed once open). */
  sessionId: SessionId;
  root: string;

  // Query knobs (bound to the input row).
  pattern: string;
  kind: SearchKind;
  regex: boolean;
  caseSensitive: boolean;
  include: string;
  exclude: string;
  contentRemote: boolean;

  // Run state.
  state: SearchRunState | null;
  strategy: SearchStrategy;
  filesScanned: number;
  hitCount: number;
  truncated: boolean;
  note: string | null;
  error: string | null;
  hits: SearchHit[];

  unlisten: (() => void) | null;

  /** Open the overlay rooted at a connection + path; the user types + runs. */
  openFor: (sessionId: SessionId, path: string) => void;
  setPattern: (p: string) => void;
  setKind: (k: SearchKind) => void;
  setRegex: (on: boolean) => void;
  setCaseSensitive: (on: boolean) => void;
  setInclude: (s: string) => void;
  setExclude: (s: string) => void;
  setContentRemote: (on: boolean) => void;
  /** Start (or restart) the search with the current query. */
  run: () => Promise<void>;
  cancel: () => Promise<void>;
  close: () => void;
}

function fromSnapshot(s: SearchSnapshot) {
  return {
    state: s.state,
    strategy: s.strategy,
    filesScanned: s.filesScanned,
    hitCount: s.hitCount,
    truncated: s.truncated,
    note: s.note ?? null,
    error: s.error ?? null,
    // The done snapshot carries the authoritative hit list; prefer it over the
    // streamed batches (dedupes any race on `searchId`).
    ...(s.hits ? { hits: s.hits } : {}),
  };
}

const RESET = {
  searchId: null,
  state: null as SearchRunState | null,
  strategy: "generic" as SearchStrategy,
  filesScanned: 0,
  hitCount: 0,
  truncated: false,
  note: null,
  error: null,
  hits: [] as SearchHit[],
};

// A generation owns both the listener and native run. Closing, reopening or
// canceling a pending start invalidates all its outstanding IPC continuations.
let generation = 0;

function forgetSearch(id: string | null) {
  if (id) {
    void ipc.searchForget(id).catch((error) =>
      console.warn("Couldn't forget search", messageOf(error))
    );
  }
}

export const useSearch = create<SearchStoreState>((set, get) => ({
  open: false,
  sessionId: LOCAL_SESSION,
  root: "",
  pattern: "",
  kind: "name",
  regex: false,
  caseSensitive: false,
  include: "",
  exclude: "",
  contentRemote: false,
  ...RESET,
  unlisten: null,

  openFor: (sessionId, path) => {
    generation++;
    const previous = get();
    previous.unlisten?.();
    forgetSearch(previous.searchId);
    set({
      open: true,
      sessionId,
      root: path,
      pattern: "",
      kind: "name",
      regex: false,
      caseSensitive: false,
      include: "",
      exclude: "",
      contentRemote: false,
      unlisten: null,
      ...RESET,
    });
  },

  setPattern: (pattern) => set({ pattern }),
  setKind: (kind) => set({ kind }),
  setRegex: (regex) => set({ regex }),
  setCaseSensitive: (caseSensitive) => set({ caseSensitive }),
  setInclude: (include) => set({ include }),
  setExclude: (exclude) => set({ exclude }),
  setContentRemote: (contentRemote) => set({ contentRemote }),

  run: async () => {
    const prev = get();
    if (!prev.open || !prev.pattern.trim() || prev.state === "searching") return;
    const owner = ++generation;
    const current = () => generation === owner;
    prev.unlisten?.();
    forgetSearch(prev.searchId);
    set({ ...RESET, state: "searching", unlisten: null });

    const query: SearchQuery = {
      pattern: prev.pattern,
      kind: prev.kind,
      regex: prev.regex,
      caseSensitive: prev.caseSensitive,
      includeGlobs: splitGlobs(prev.include),
      excludeGlobs: splitGlobs(prev.exclude),
      contentRemote: prev.contentRemote,
      maxResults: 1000,
      maxFileBytes: 8 * 1024 * 1024,
    };

    let terminalPending = false;
    const fail = (error: unknown) => {
      if (!current()) return;
      const active = get();
      generation++;
      active.unlisten?.();
      forgetSearch(active.searchId);
      set({ searchId: null, unlisten: null, state: "error", error: messageOf(error) });
      toastError(error, "Couldn't complete the search");
    };
    const finish = async (id: string) => {
      // The native done event intentionally omits the full hit list.
      // Fetch it even when the streamed events appeared to be complete.
      terminalPending = true;
      try {
        const snap = await ipc.searchResult(id);
        if (!current() || get().searchId !== id) return;
        if (snap.state !== "done" || !snap.hits) {
          throw new Error("Complete search results are unavailable");
        }
        set(fromSnapshot(snap));
      } catch (error) {
        fail(error);
      }
    };

    try {
      const unlisten = await onSearchEvent((kind, payload) => {
        if (!current() || !payload || payload.id !== get().searchId ||
            get().state !== "searching" || terminalPending) return;
        if (kind === "progress") {
          const p = payload as SearchProgress;
          set({ strategy: p.strategy, filesScanned: p.filesScanned, hitCount: p.hitCount });
        } else if (kind === "hit") {
          const b = payload as SearchHitBatch;
          set((s) => ({ hits: [...s.hits, ...b.hits] }));
        } else if (kind === "done") {
          void finish(payload.id);
        } else {
          set(fromSnapshot(payload as SearchSnapshot));
        }
      });
      if (!current()) {
        unlisten();
        return;
      }
      set({ unlisten });
      const searchId = await ipc.searchStart(prev.sessionId, prev.root, query);
      if (!current()) {
        forgetSearch(searchId);
        return;
      }
      set({ searchId });
      // Reconcile completion before the native ID was returned to the UI.
      const snap = await ipc.searchResult(searchId);
      if (!current() || get().searchId !== searchId ||
          get().state !== "searching" || terminalPending) return;
      if (snap.state === "done" && !snap.hits) {
        await finish(searchId);
      } else if (snap.state !== "searching") {
        set(fromSnapshot(snap));
      }
    } catch (error) {
      fail(error);
    }
  },

  cancel: async () => {
    const { searchId, state, unlisten } = get();
    if (state !== "searching") return;
    if (!searchId) {
      generation++;
      unlisten?.();
      set({ unlisten: null, state: "canceled" });
      return;
    }
    const owner = generation;
    try {
      await ipc.searchCancel(searchId);
    } catch (error) {
      if (generation !== owner || get().searchId !== searchId) return;
      const detail = messageOf(error);
      set({ error: detail });
      toastError(error, "Couldn't cancel the search");
    }
  },

  close: () => {
    const { searchId, unlisten } = get();
    generation++;
    forgetSearch(searchId);
    unlisten?.();
    set({ open: false, unlisten: null, ...RESET });
  },
}));
