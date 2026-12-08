import { create } from "zustand";
import { ipc } from "@/lib/ipc";
import { toast } from "./toastStore";
import { toastError, messageOf } from "@/lib/errors";
import type { ConnectionProfile, SessionId } from "@/lib/types";
import { useTerminals } from "./terminalsStore";
import { redactSensitiveText } from "@/lib/redact";

// A slow bridge IPC response must not restore a previously selected tab.
// Serialize and coalesce focus updates so the final native bridge target
// always matches the most recent user intent, even if an earlier call fails.
let desiredBridgeSession: SessionId | null = null;
let bridgeSyncActive = false;

function syncBridgeActiveSession(sessionId: SessionId | null): void {
  desiredBridgeSession = sessionId;
  if (bridgeSyncActive) return;
  bridgeSyncActive = true;
  void (async () => {
    try {
      let target: SessionId | null;
      do {
        target = desiredBridgeSession;
        try {
          await ipc.bridgeSetActiveSession(target);
        } catch (error) {
          console.warn(
            "Couldn't synchronize Agent Bridge active session",
            redactSensitiveText(error, 240)
          );
        }
      } while (target !== desiredBridgeSession);
    } finally {
      bridgeSyncActive = false;
    }
  })();
}

// Never let an older completed handshake replace the user's latest selected tab.
let focusIntentSerial = 0;
// Older profile reloads cannot overwrite a newer saved-site snapshot.
let profileLoadSerial = 0;
// Only the latest request for a live session can update its health indicator.
const healthCheckSerial = new Map<SessionId, number>();
const pendingConnections = new Map<string, Promise<void>>();
// Zatvaranje sesije mora biti jedinstveno, čak i pri višestrukim klikovima.
const pendingDisconnections = new Map<SessionId, Promise<void>>();

function trackConnection(
  key: string,
  set: (partial: Partial<ConnectionsState>) => void,
  operation: () => Promise<void>
): Promise<void> {
  const existing = pendingConnections.get(key);
  if (existing) return existing;

  set({ connecting: true, error: null });
  const promise = operation();
  pendingConnections.set(key, promise);

  const finish = () => {
    if (pendingConnections.get(key) === promise) {
      pendingConnections.delete(key);
    }
    set({ connecting: pendingConnections.size > 0 });
  };
  void promise.then(finish, finish);
  return promise;
}

// One live connection. The backend keeps every session alive in a map, so the
// app can hold several at once; this is the frontend's view of them.
export type ConnectionHealthState = "unknown" | "checking" | "healthy" | "unhealthy";

export interface LiveSession {
  sessionId: SessionId;
  profileId: string;
  /** True for Quick Connect sessions that are intentionally never persisted. */
  ephemeral?: boolean;
  health: ConnectionHealthState;
}

interface ConnectionsState {
  profiles: ConnectionProfile[];
  /** Every live connection, in the order they were opened. */
  sessions: LiveSession[];
  /** The focused session — drives the browser, terminal and status bar. */
  activeSessionId: SessionId | null;
  /** Profile of the focused session; kept in sync with activeSessionId. */
  activeProfileId: string | null;
  connecting: boolean;
  error: string | null;

  loadProfiles: () => Promise<void>;
  saveProfile: (p: ConnectionProfile) => Promise<void>;
  duplicateProfile: (id: string) => Promise<ConnectionProfile>;
  /** Save several profiles with a single reload at the end (group rename etc). */
  saveProfiles: (ps: ConnectionProfile[]) => Promise<void>;
  /** Persist a drag-and-drop rail order (every profile id, display order).
   *  Optionally re-homes the dragged profile into a new group first. */
  reorderProfiles: (
    ids: string[],
    groupChange?: { id: string; group: string | undefined }
  ) => Promise<void>;
  deleteProfile: (id: string) => Promise<void>;
  /** Connect to a profile, or focus its existing session if already open. */
  connect: (profileId: string) => Promise<void>;
  /** Connect with an in-memory profile without writing credentials or profile data. */
  connectTemporary: (profile: ConnectionProfile) => Promise<void>;
  /** Revalidate a live FTP/FTPS/SFTP transport without reconnecting it. */
  checkHealth: (sessionId?: SessionId) => Promise<boolean>;
  /** Disconnect one session (defaults to the active one). */
  disconnect: (sessionId?: SessionId) => Promise<void>;
  /** Focus an already-open session. */
  setActiveSession: (sessionId: SessionId) => void;
}

export const useConnections = create<ConnectionsState>((set, get) => ({
  profiles: [],
  sessions: [],
  activeSessionId: null,
  activeProfileId: null,
  connecting: false,
  error: null,

  loadProfiles: async () => {
    const request = ++profileLoadSerial;
    const persisted = await ipc.listProfiles();
    if (request !== profileLoadSerial) return;
    const state = get();
    const ephemeralIds = new Set(
      state.sessions.filter((session) => session.ephemeral).map((session) => session.profileId)
    );
    const ephemeral = state.profiles.filter((profile) => ephemeralIds.has(profile.id));
    const persistedIds = new Set(persisted.map((profile) => profile.id));
    set({ profiles: [...persisted, ...ephemeral.filter((profile) => !persistedIds.has(profile.id))] });
  },

  saveProfile: async (p) => {
    await ipc.saveProfile(p);
    await get().loadProfiles();
  },

  duplicateProfile: async (id) => {
    const duplicated = await ipc.duplicateProfile(id);
    await get().loadProfiles();
    return duplicated;
  },

  saveProfiles: async (ps) => {
    try {
      for (const p of ps) await ipc.saveProfile(p);
    } catch (error) {
      // Earlier writes may already be durable. Reflect the actual native
      // snapshot rather than leaving stale group names after a partial save.
      try {
        await get().loadProfiles();
      } catch (refreshError) {
        toastError(refreshError, "Couldn't refresh saved sites");
      }
      throw error;
    }
    await get().loadProfiles();
  },

  reorderProfiles: async (ids, groupChange) => {
    try {
      if (groupChange) {
        const p = get().profiles.find((x) => x.id === groupChange.id);
        if (!p) throw new Error("The selected site is no longer available.");
        await ipc.saveProfile({ ...p, group: groupChange.group });
      }
      await ipc.reorderProfiles(ids);
    } catch (error) {
      // Re-homing and reordering are separate native commits. Never claim
      // rollback, and reload even when the second operation failed.
      try {
        await get().loadProfiles();
      } catch (refreshError) {
        toastError(refreshError, "Couldn't refresh saved sites");
      }
      throw error;
    }
    await get().loadProfiles();
  },

  deleteProfile: async (id) => {
    // Delete durable profile data first. If deletion fails, keep any live
    // session usable; if it succeeds, close sessions that no longer have saved
    // metadata. This avoids disconnecting the user for a failed delete.
    await ipc.deleteProfile(id);
    const live = get().sessions.filter((session) => session.profileId === id);
    for (const session of live) {
      await get().disconnect(session.sessionId);
    }
    await get().loadProfiles();
  },

  connect: (profileId) => {
    const intent = ++focusIntentSerial;
    return trackConnection(`saved:${profileId}`, set, async () => {
      // Already connected to this profile? Just focus its tab.
      const closing = get().sessions.find((session) => session.profileId === profileId);
      const teardown = closing && pendingDisconnections.get(closing.sessionId);
      if (teardown) await teardown;
      const existing = get().sessions.find((session) => session.profileId === profileId);
      if (existing) {
        get().setActiveSession(existing.sessionId);
        void get().checkHealth(existing.sessionId);
        return;
      }

      const profile = get().profiles.find((item) => item.id === profileId);
      try {
        const sessionId = await ipc.connect(profileId);
        // A concurrent caller for the same profile reuses this exact promise,
        // so this is the only path that can append the resulting live session.
        const shouldFocus = intent === focusIntentSerial;
        set((state) => ({
          sessions: state.sessions.some((session) => session.sessionId === sessionId)
            ? state.sessions
            : [...state.sessions, { sessionId, profileId, health: "unknown" }],
          ...(shouldFocus ? { activeSessionId: sessionId, activeProfileId: profileId } : {}),
        }));
        if (shouldFocus) syncBridgeActiveSession(sessionId);
        void get().checkHealth(sessionId);
        toast.success(
          "Connected",
          profile
            ? `${profile.name} — ${profile.username}@${profile.host}`
            : undefined
        );
        // Refresh persisted profile metadata such as lastUsed without disturbing
        // any active ephemeral Quick Connect profiles.
        void get().loadProfiles().catch((error) =>
          toastError(error, "Connected, but couldn't refresh saved sites")
        );
      } catch (error) {
        set({ error: messageOf(error) });
        toastError(
          error,
          profile ? `Couldn't connect to ${profile.name}` : "Connection failed"
        );
        throw error;
      }
    }).then(() => {
      // Repeated requests share a handshake, but the last focus intent wins.
      if (intent !== focusIntentSerial) return;
      const session = get().sessions.find((item) => item.profileId === profileId);
      if (session && get().activeSessionId !== session.sessionId) {
        get().setActiveSession(session.sessionId);
      }
    });
  },

  connectTemporary: (profile) => {
    const intent = ++focusIntentSerial;
    return trackConnection(`temporary:${profile.id}`, set, async () => {
      const closing = get().sessions.find((session) => session.profileId === profile.id);
      const teardown = closing && pendingDisconnections.get(closing.sessionId);
      if (teardown) await teardown;
      const existing = get().sessions.find(
        (session) => session.profileId === profile.id
      );
      if (existing) {
        get().setActiveSession(existing.sessionId);
        void get().checkHealth(existing.sessionId);
        return;
      }

      try {
        const sessionId = await ipc.connectEphemeral(profile);
        // Keep only nonsecret display metadata for an active temporary session.
        // The backend already owns the connected transport; a UI profile must
        // not retain the password or private-key passphrase after Connect.
        const sessionProfile: ConnectionProfile = {
          ...profile,
          auth: profile.auth.kind === "password"
            ? { kind: "password", password: "" }
            : profile.auth.kind === "key"
              ? { ...profile.auth, passphrase: undefined }
              : profile.auth,
        };
        const shouldFocus = intent === focusIntentSerial;
        set((state) => ({
          profiles: state.profiles.some((item) => item.id === profile.id)
            ? state.profiles
            : [...state.profiles, sessionProfile],
          sessions: state.sessions.some((session) => session.sessionId === sessionId)
            ? state.sessions
            : [
                ...state.sessions,
                { sessionId, profileId: profile.id, ephemeral: true, health: "unknown" },
              ],
          ...(shouldFocus ? { activeSessionId: sessionId, activeProfileId: profile.id } : {}),
        }));
        if (shouldFocus) syncBridgeActiveSession(sessionId);
        void get().checkHealth(sessionId);
        toast.success(
          "Connected",
          `${profile.name} — ${profile.username}@${profile.host}`
        );
      } catch (error) {
        set({ error: messageOf(error) });
        toastError(error, `Couldn't connect to ${profile.name}`);
        throw error;
      }
    }).then(() => {
      if (intent !== focusIntentSerial) return;
      const session = get().sessions.find((item) => item.profileId === profile.id);
      if (session && get().activeSessionId !== session.sessionId) {
        get().setActiveSession(session.sessionId);
      }
    });
  },

  checkHealth: async (sessionId) => {
    const sid = sessionId ?? get().activeSessionId;
    if (!sid || pendingDisconnections.has(sid)) return false;

    const target = get().sessions.find((session) => session.sessionId === sid);
    if (!target) return false;
    const profile = get().profiles.find((item) => item.id === target.profileId);
    if (!profile || !["ftp", "ftps", "sftp"].includes(profile.protocol)) {
      return false;
    }
    const request = (healthCheckSerial.get(sid) ?? 0) + 1;
    healthCheckSerial.set(sid, request);

    set((state) => ({
      sessions: state.sessions.map((session) =>
        session.sessionId === sid ? { ...session, health: "checking" } : session
      ),
    }));

    try {
      const result = await ipc.checkSessionHealth(sid);
      if (healthCheckSerial.get(sid) !== request) return false;
      set((state) => ({
        sessions: state.sessions.map((session) =>
          session.sessionId === sid
            ? { ...session, health: result.healthy ? "healthy" : "unhealthy" }
            : session
        ),
      }));
      return result.healthy;
    } catch (error) {
      if (healthCheckSerial.get(sid) !== request) return false;
      set((state) => ({
        sessions: state.sessions.map((session) =>
          session.sessionId === sid ? { ...session, health: "unhealthy" } : session
        ),
      }));
      console.warn("Connection health check failed", redactSensitiveText(error, 240));
      return false;
    }
  },

  disconnect: (sessionId) => {
    const sid = sessionId ?? get().activeSessionId;
    if (!sid) return Promise.resolve();
    const pending = pendingDisconnections.get(sid);
    if (pending) return pending;
    const target = get().sessions.find((session) => session.sessionId === sid);
    if (!target) return Promise.resolve();
    if (get().activeSessionId === sid) ++focusIntentSerial;
    healthCheckSerial.delete(sid);

    // Odgoda do mikroreda omogućuje registraciju zaključavanja prije IPC-a.
    const operation = Promise.resolve().then(async () => {
      const profile = get().profiles.find((p) => p.id === target.profileId);
      let confirmed = false;
      try {
        await ipc.disconnect(sid);
        confirmed = true;
      } catch (error) {
        // A dropped/broken transport may make the backend disconnect fail even
        // though the UI still has to forget the dead session. Surface the real
        // backend error, then continue the local cleanup instead of failing
        // silently or leaving a stale Connected state behind.
        toastError(error, profile ? `Couldn't cleanly disconnect from ${profile.name}` : "Disconnect failed");
      }
      useTerminals.getState().dropSessionTabs(sid);
      set((s) => {
        const sessions = s.sessions.filter((x) => x.sessionId !== sid);
        const profiles = target?.ephemeral && !sessions.some((x) => x.profileId === target.profileId)
          ? s.profiles.filter((p) => p.id !== target.profileId)
          : s.profiles;
        // If we closed the focused session, fall back to the most recent one.
        let activeSessionId = s.activeSessionId;
        let activeProfileId = s.activeProfileId;
        if (s.activeSessionId === sid) {
          const next = sessions[sessions.length - 1] ?? null;
          activeSessionId = next?.sessionId ?? null;
          activeProfileId = next?.profileId ?? null;
        }
        return { profiles, sessions, activeSessionId, activeProfileId };
      });
      syncBridgeActiveSession(get().activeSessionId);
      // Lokalno čišćenje nije dokaz da je nativni IPC zatvorio transport.
      if (confirmed) toast.info("Disconnected", profile?.name);
    }).finally(() => {
      pendingDisconnections.delete(sid);
    });
    pendingDisconnections.set(sid, operation);
    return operation;
  },

  setActiveSession: (sessionId) => {
    const target = get().sessions.find((s) => s.sessionId === sessionId);
    if (!target) return;
    ++focusIntentSerial;
    set({ activeSessionId: sessionId, activeProfileId: target.profileId });
    // Keep the Agent Bridge aware of which connection the user is focused on.
    syncBridgeActiveSession(sessionId);
  },
}));
