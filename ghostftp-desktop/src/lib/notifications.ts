// Desktop notifications (Plan 16 Phase 3). A small, curated set of OS toasts for
// events that matter when Ghost FTP isn't focused: a transfer batch draining the
// active queue, a folder-sync pair entering its error state, and an
// edit-in-place save failing (the user may have Ghost FTP hidden while editing).
//
// The events are decided and gated *here* rather than in the Rust backend
// because the frontend already tracks all of this state (the transfer stream,
// the sync store, the editor error event) and can cheaply check window focus.
// Everything is behind the `notifications` setting (opt-in, unfocused-only),
// permission is never requested by a background event; Preferences owns the explicit opt-in, and clicking a
// toast focuses the window (and, where it applies, opens the relevant panel).
import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
  onAction,
} from "@tauri-apps/plugin-notification";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useSettings } from "@/stores/settingsStore";
import { useSync } from "@/stores/syncStore";
import { onTransferEvent, onEditError } from "@/lib/ipc";
import { useLayout } from "@/stores/layoutStore";
import { redactSensitiveText } from "@/lib/redact";
import { tr } from "@/lib/i18n";

type Permission = "unknown" | "granted" | "denied";
let permission: Permission = "unknown";

/** Passive permission probe used by background notification events. */
async function ensurePermission(): Promise<boolean> {
  if (permission === "granted") return true;
  if (permission === "denied") return false;
  try {
    const granted = await isPermissionGranted();
    permission = granted ? "granted" : "denied";
    return granted;
  } catch {
    permission = "denied";
    return false;
  }
}

/** Explicit Preferences action. This is the only path allowed to trigger an OS permission prompt. */
export async function requestDesktopNotificationPermission(): Promise<boolean> {
  try {
    let granted = await isPermissionGranted();
    if (!granted) granted = (await requestPermission()) === "granted";
    permission = granted ? "granted" : "denied";
    return granted;
  } catch {
    permission = "denied";
    return false;
  }
}

async function windowFocused(): Promise<boolean> {
  try {
    return await getCurrentWindow().isFocused();
  } catch {
    // Fall back to the DOM's own idea of focus if the window API is unavailable.
    try {
      return document.hasFocus();
    } catch {
      return true; // assume focused → suppress, the safe default
    }
  }
}

/** Wire the curated events. Returns a cleanup that removes every listener. */
export function initNotifications(): () => void {
  const cleanups: Array<() => void> = [];
  let cancelled = false;
  // A route belongs to this subscription lifecycle, never a disposed mount.
  let lastRoute: (() => void) | null = null;

  async function notify(title: string, body: string, route?: () => void): Promise<boolean> {
    if (cancelled || !useSettings.getState().notifications.enabled) return false;
    if (!(await ensurePermission())) return false;
    // Permission and focus calls cross native await points. Recheck the live
    // preference and ownership so a disposed listener cannot send a toast.
    const settings = useSettings.getState().notifications;
    if (cancelled || !settings.enabled) return false;
    if (settings.unfocusedOnly && (await windowFocused())) return false;
    const latest = useSettings.getState().notifications;
    if (cancelled || !latest.enabled ||
        (latest.unfocusedOnly && !settings.unfocusedOnly)) return false;
    try {
      sendNotification({
        title: redactSensitiveText(title, 120),
        body: redactSensitiveText(body, 280),
      });
      lastRoute = route ?? null;
      return true;
    } catch {
      return false;
    }
  }

  const track = (p: Promise<() => void>) => {
    void p
      .then((un) => {
        if (cancelled) un();
        else cleanups.push(un);
      })
      .catch((error) => {
        console.warn("Couldn't attach a desktop-notification event listener", redactSensitiveText(error, 240));
      });
  };

  // Track only actual live transfers; terminal events can arrive through
  // either the dedicated event or an updated row. Remove each ID once.
  const active = new Set<string>();
  const counts = { done: 0, error: 0, skipped: 0, canceled: 0 };

  const flushBatch = () => {
    const body = [
      [counts.done, "Done"],
      [counts.error, "Failed"],
      [counts.skipped, "Skipped"],
      [counts.canceled, "Canceled"],
    ] as const;
    const summary = body.filter(([count]) => count > 0)
      .map(([count, label]) => `${tr(label)}: ${count}`).join(" · ");
    counts.done = counts.error = counts.skipped = counts.canceled = 0;
    if (!summary) return;
    void notify(tr("Transfers"), summary, () => {
      try {
        useLayout.getState().openDialog("transferCenter");
      } catch (error) {
        console.warn("Couldn't route a transfer notification to Transfers", redactSensitiveText(error, 240));
      }
    });
  };

  track(onTransferEvent((kind, t) => {
    if (cancelled) return;
    const id = t.id;
    switch (t.status) {
      case "queued":
      case "transferring":
      case "paused":
        if (kind === "added" || kind === "progress" || kind === "updated") active.add(id);
        break;
      case "done":
      case "error":
      case "skipped":
      case "canceled":
        if (active.delete(id)) {
          counts[t.status]++;
          if (active.size === 0) flushBatch();
        }
        break;
    }
  }));

  // ---- Edit-in-place save failures ----
  track(onEditError((e) => {
    if (cancelled) return;
    const name = e.remotePath.split(/[\\/]/).pop() || e.remotePath;
    void notify(tr("Couldn't save edit"), `${name}: ${e.message}`);
  }));

  // ---- Folder-sync pairs entering their error state ----
  // Diff the sync store's pair list on every change; notify on a transition
  // *into* "error" (not while it stays there) so we don't repeat.
  const prevErr = new Map<string, boolean>();
  // Seed with the current state so a pair already in error at boot doesn't
  // fire a stale toast.
  for (const p of useSync.getState().pairs ?? []) prevErr.set(p.id, p.state === "error");
  const unsubSync = useSync.subscribe((state) => {
    if (cancelled) return;
    const pairs = state.pairs ?? [];
    const currentIds = new Set(pairs.map((pair) => pair.id));
    for (const id of prevErr.keys()) {
      if (!currentIds.has(id)) prevErr.delete(id);
    }
    for (const p of pairs) {
      const was = prevErr.get(p.id) ?? false;
      const now = p.state === "error";
      if (now && !was) {
        void notify(
          tr("Folder sync error"),
          `${p.name}: ${p.lastError ?? tr("Sync failed")}`,
          () => {
            try {
              useLayout.getState().openDialog("settings");
            } catch (error) {
              console.warn("Couldn't route a sync notification to Preferences", redactSensitiveText(error, 240));
            }
          }
        );
      }
      prevErr.set(p.id, now);
    }
  });
  cleanups.push(unsubSync);

  // ---- Click-to-focus (best-effort; toast-click support varies by OS) ----
  void onAction(() => {
    if (cancelled) return;
    void getCurrentWindow().setFocus().catch((error) => {
      console.warn("Couldn't focus Ghost FTP from a notification action", redactSensitiveText(error, 240));
    });
    try {
      lastRoute?.();
    } catch (error) {
      console.warn("Couldn't run the notification route action", redactSensitiveText(error, 240));
    }
  })
    .then((listener) => {
      const un = () => {
        void listener.unregister().catch((error) =>
          console.warn("Couldn't unregister the notification action listener", redactSensitiveText(error, 240))
        );
      };
      if (cancelled) un();
      else cleanups.push(un);
    })
    .catch((error) => {
      console.warn("Notification action callbacks are unavailable on this platform", redactSensitiveText(error, 240));
    });

  return () => {
    if (cancelled) return;
    cancelled = true;
    lastRoute = null;
    active.clear();
    prevErr.clear();
    for (const c of cleanups.splice(0)) {
      try {
        c();
      } catch (error) {
        console.warn("Couldn't clean up a desktop-notification listener", redactSensitiveText(error, 240));
      }
    }
  };
}
