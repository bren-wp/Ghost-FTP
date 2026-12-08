// Terminal instance registry. xterm instances — and the DOM node each one
// renders into — live here outside React, keyed by a stable pane id. React
// components are thin viewports: on mount they `attach(el)` the cached node,
// on unmount they `detach()` it; the instance (and its scrollback, PTY, and
// listeners) survives remounts, dock toggles, split-tree restructures and HMR.
// Disposal is driven explicitly by the terminals store, never by a React unmount.
//
// This is what makes split panes cheap: re-parenting a pane in the layout tree
// remounts its React node, but the xterm element is just moved, not rebuilt.

import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { ipc, onTerminalData, onTerminalExit } from "./ipc";
import { attachSuggestions, type SuggestHandle } from "./termSuggest";
import { registerTerminalPane } from "./termInput";
import { isTerminalChord } from "./terminalChords";
import { redactSensitiveText } from "./redact";
import { useSettings, TERMINAL_THEMES } from "@/stores/settingsStore";
import { useConnections } from "@/stores/connectionsStore";
import type { SessionId } from "./types";

export type TermStatus = "opening" | "ready" | "exited";

export interface PaneState {
  status: TermStatus;
  error: string | null;
  exitCode: number | null;
}

export interface PaneEntry {
  paneId: string;
  sessionId: SessionId;
  term: XTerm;
  /** The host node the xterm rendered into — cached and re-parented on attach. */
  element: HTMLDivElement;
  getTerminalId(): string | null;
  attach(container: HTMLElement): void;
  /** Remove the cached node from the DOM. Pass the container this pane was
   *  attached to so a re-parent (split restructure / StrictMode) doesn't pull
   *  the node out of a DIFFERENT leaf that just adopted it. */
  detach(container?: HTMLElement): void;
  /** Re-measure to fill the current container. Safe to call when hidden. */
  refit(): void;
  /** Subscribe to status changes; fires immediately with the current state. */
  subscribe(cb: (s: PaneState) => void): () => void;
}

interface InternalEntry extends PaneEntry {
  state: PaneState;
  listeners: Set<(s: PaneState) => void>;
  suggest: SuggestHandle;
  unregisterInput: () => void;
  unlistenData: (() => void) | null;
  unlistenExit: (() => void) | null;
  disposables: Array<{ dispose: () => void }>;
  onWindowResize: () => void;
  disposed: boolean;
  terminalId: string | null;
}

const panes = new Map<string, InternalEntry>();

function clearNativeListeners(entry: InternalEntry): void {
  const unlistenData = entry.unlistenData;
  const unlistenExit = entry.unlistenExit;
  entry.unlistenData = null;
  entry.unlistenExit = null;
  unlistenData?.();
  unlistenExit?.();
}

export function hasPane(paneId: string): boolean {
  return panes.has(paneId);
}

export function getPane(paneId: string): PaneEntry | undefined {
  return panes.get(paneId);
}

/** Get the pane for `paneId`, creating (and opening a PTY for) it if absent.
 *  Idempotent: a second call with the same id returns the live instance. */
export function acquirePane(
  paneId: string,
  opts: { sessionId: SessionId; initialCommand?: string }
): PaneEntry {
  const existing = panes.get(paneId);
  if (existing) return existing;

  const { sessionId, initialCommand } = opts;
  // Each acquisition has a fresh correlation ID, even after pane remount/HMR.
  // Native output may arrive before the open command resolves.
  const requestId = crypto.randomUUID();
  const {
    terminalFontSize,
    terminalFontFamily,
    terminalTheme,
    terminalScrollback,
  } = useSettings.getState();

  const term = new XTerm({
    fontFamily: terminalFontFamily,
    fontSize: terminalFontSize,
    scrollback: terminalScrollback,
    theme: TERMINAL_THEMES[terminalTheme],
    cursorBlink: true,
    allowProposedApi: true,
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.loadAddon(new WebLinksAddon());

  // The xterm renders into this cached node; React only re-parents it. Opening
  // on a detached element is fine — content is buffered and shown once attached.
  const element = document.createElement("div");
  element.className = "h-full w-full";
  term.open(element);

  const entry: InternalEntry = {
    paneId,
    sessionId,
    term,
    element,
    state: { status: "opening", error: null, exitCode: null },
    listeners: new Set(),
    disposed: false,
    terminalId: null,
    suggest: null as unknown as SuggestHandle,
    unregisterInput: () => {},
    unlistenData: null,
    unlistenExit: null,
    disposables: [],
    onWindowResize: () => {},
    getTerminalId: () => entry.terminalId,
    attach: (container) => {
      if (element.parentElement !== container) container.appendChild(element);
    },
    detach: (container) => {
      // Only pull the node if it still lives in the container we were asked
      // about (or unconditionally when none is given, e.g. on dispose).
      if (container && element.parentElement !== container) return;
      element.parentElement?.removeChild(element);
    },
    refit: () => {
      try {
        fit.fit();
      } catch (error) {
        console.warn("Couldn't refit docked terminal", redactSensitiveText(error, 240));
      }
    },
    subscribe: (cb) => {
      entry.listeners.add(cb);
      cb(entry.state);
      return () => entry.listeners.delete(cb);
    },
  };

  const setState = (patch: Partial<PaneState>) => {
    if (entry.disposed) return;
    entry.state = { ...entry.state, ...patch };
    for (const cb of entry.listeners) cb(entry.state);
  };

  const setPaneError = (context: string, error: unknown) => {
    setState({
      error: `${context}: ${redactSensitiveText(error, 240)}`,
    });
  };

  // History is keyed by profile so suggestions can be reused across panes and
  // reconnects during the current Ghost FTP process only.
  const historyKey =
    useConnections
      .getState()
      .sessions.find((x) => x.sessionId === sessionId)?.profileId ?? sessionId;
  entry.suggest = attachSuggestions(term, {
    historyKey,
    send: (data) => {
      if (entry.terminalId) ipc.terminalWrite(entry.terminalId, data).catch((error) => setPaneError("Terminal write failed", error));
    },
    swallowKey: isTerminalChord,
  });

  entry.unregisterInput = registerTerminalPane(paneId, {
    write: (data) => {
      if (entry.terminalId) ipc.terminalWrite(entry.terminalId, data).catch((error) => setPaneError("Terminal write failed", error));
    },
    focus: () => term.focus(),
  });

  entry.disposables.push(
    term.onData((data) => {
      if (entry.terminalId) ipc.terminalWrite(entry.terminalId, data).catch((error) => setPaneError("Terminal write failed", error));
    })
  );
  entry.disposables.push(
    term.onResize(({ cols, rows }) => {
      if (entry.terminalId)
        ipc.terminalResize(entry.terminalId, cols, rows).catch((error) => setPaneError("Terminal resize failed", error));
    })
  );
  // Copy-on-select (PuTTY style); read the toggle live so Settings takes effect
  // without reopening. Empty selections are ignored so we don't wipe the board.
  entry.disposables.push(
    term.onSelectionChange(() => {
      if (!useSettings.getState().terminalCopyOnSelect) return;
      const text = term.getSelection();
      if (text) navigator.clipboard.writeText(text).catch((error) => setPaneError("Clipboard copy failed", error));
    })
  );

  entry.onWindowResize = () => entry.refit();
  window.addEventListener("resize", entry.onWindowResize);

  // Open the PTY and wire its lifecycle. Each awaited listener registration is
  // disposal-aware so closing a pane during startup cannot strand a native
  // event listener after disposePane() has already run.
  (async () => {
    try {
      const unlistenData = await onTerminalData((e) => {
        if (!entry.disposed && e.requestId === requestId) term.write(e.data);
      });
      if (entry.disposed) {
        unlistenData();
        return;
      }
      entry.unlistenData = unlistenData;

      const unlistenExit = await onTerminalExit((e) => {
        if (!entry.disposed && e.requestId === requestId) {
          entry.terminalId = null;
          setState({
            status: "exited",
            exitCode: e.code ?? null,
          });
          term.writeln(
            `\r\n\x1b[33m[session ended${
              e.code !== null ? ` (exit ${e.code})` : ""
            }]\x1b[0m`
          );
        }
      });
      if (entry.disposed) {
        // disposePane() already cleaned the data listener; this listener was
        // registered after that cleanup and therefore must be released here.
        unlistenExit();
        return;
      }
      entry.unlistenExit = unlistenExit;

      const id = await ipc.openTerminal(sessionId, term.cols || 80, term.rows || 24, requestId);
      if (entry.disposed) {
        // The pane may have been disposed while the native PTY was opening.
        // Its listeners were already released by disposePane(); close the
        // just-created PTY immediately and do not touch the disposed xterm.
        entry.terminalId = null;
        void ipc.closeTerminal(id).catch((error) =>
          console.warn(
            "Couldn't close disposed terminal",
            redactSensitiveText(error, 240)
          )
        );
        return;
      }

      // An immediate exit is authoritative, even if open resolves afterwards.
      if (entry.state.status === "exited") return;
      entry.terminalId = id;
      setState({ status: "ready" });
      term.focus();
      // "Open terminal here" seeds a cd; run it once the shell is live.
      if (initialCommand) {
        ipc.terminalWrite(id, initialCommand).catch((error) =>
          setPaneError("Terminal command failed", error)
        );
      }
    } catch (error) {
      clearNativeListeners(entry);
      if (!entry.disposed) {
        setState({
          status: "exited",
          error: redactSensitiveText(error, 320),
        });
      }
    }
  })();

  panes.set(paneId, entry);
  return entry;
}

/** Fully tear down a pane (store-driven, on tab/pane close or disconnect). */
export function disposePane(paneId: string): void {
  const entry = panes.get(paneId);
  if (!entry) return;
  panes.delete(paneId);
  entry.disposed = true;
  window.removeEventListener("resize", entry.onWindowResize);
  entry.unregisterInput();
  entry.suggest.dispose();
  for (const d of entry.disposables) d.dispose();
  clearNativeListeners(entry);
  if (entry.terminalId) {
    void ipc.closeTerminal(entry.terminalId).catch((error) =>
      console.warn(
        "Couldn't close docked terminal",
        redactSensitiveText(error, 240)
      )
    );
  }
  entry.detach();
  entry.term.dispose();
}

// HMR: dispose every live pane so a hot reload doesn't leak xterm instances or
// orphan PTYs. The store re-acquires panes on the next render.
if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    for (const id of [...panes.keys()]) disposePane(id);
  });
}
