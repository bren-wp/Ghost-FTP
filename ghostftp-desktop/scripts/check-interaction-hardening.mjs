// Ghost FTP by Brendigo
import fs from "node:fs";
import "./check-transfer-failure-review.mjs";

const read = (path) => fs.readFileSync(path, "utf8");
const failures = [];

function requireIncludes(file, required, label) {
  const source = read(file);
  for (const needle of required) {
    if (!source.includes(needle)) {
      failures.push(`${file}: missing ${label}: ${needle}`);
    }
  }
}

function requireExcludes(file, forbidden, label) {
  const source = read(file);
  for (const needle of forbidden) {
    if (source.includes(needle)) {
      failures.push(`${file}: forbidden ${label}: ${needle}`);
    }
  }
}

requireIncludes(
  "src/hooks/useDialog.ts",
  ['export { useDialog } from "@ghostftp/file-ui";'],
  "single accessible dialog hook implementation"
);
requireIncludes(
  "packages/file-ui/src/hooks/useDialog.ts",
  ["trapFocus = true", 'if (e.key !== "Tab" || !trapFocus) return;', "[enabled, trapFocus]"],
  "shared desktop and file-ui focus management"
);

requireIncludes(
  "src/components/ConfirmModal.tsx",
  [
    "FileConfirmModal",
    "onError={(error) => toastError(error",
  ],
  "desktop wrapper delegates to shared confirmation and preserves error toast"
);

requireIncludes(
  "packages/file-ui/src/components/ConfirmModal.tsx",
  [
    "const [submitting, setSubmitting] = useState(false)",
    "const submittingRef = useRef(false)",
    "if (submittingRef.current) return;",
    "submittingRef.current = true;",
    "await onConfirm();",
    "disabled={submitting}",
    "aria-busy={submitting}",
    "Action failed. Please try again.",
    "Working…",
  ],
  "shared file-ui confirm serialization"
);

requireIncludes(
  "packages/file-ui/src/components/PromptModal.tsx",
  [
    "const [submitting, setSubmitting] = useState(false)",
    "const submittingRef = useRef(false)",
    "if (submittingRef.current || value.trim().length === 0) return;",
    "submittingRef.current = true;",
    "await onSubmit(value);",
    "disabled={submitting}",
    "aria-busy={submitting}",
    "Action failed. Please try again.",
    "Working…",
  ],
  "shared file-ui prompt serialization"
);

const confirmHandler = read("packages/file-ui/src/components/ConfirmModal.tsx");
const promptHandler = read("packages/file-ui/src/components/PromptModal.tsx");
for (const [name, source] of [["confirm", confirmHandler], ["prompt", promptHandler]]) {
  const submitStart = source.indexOf(name === "confirm" ? "const confirm = async" : "const submit = async");
  const catchStart = source.indexOf("} catch", submitStart);
  const releaseStart = source.indexOf("submittingRef.current = false;", submitStart);
  if (submitStart < 0 || catchStart < 0 || releaseStart < catchStart) {
    failures.push(name + " modal: single-flight guard must remain held until successful close; release only on failure");
  }
}

requireIncludes(
  "packages/file-ui/src/components/FilePane.tsx",
  [
    "setError(errorText(e));",
    "throw e;",
    "const error = new Error(`invalid mode",
    "setError(error.message);",
    "throw error;",
  ],
  "shared file-ui operation failure propagation"
);

requireIncludes(
  "src/components/AuthPromptModal.tsx",
  [
    "messageOf(error)",
    "const [submitting, setSubmitting] = useState(false)",
    "const [generating, setGenerating] = useState<number | null>(null)",
    "const [saving, setSaving] = useState(false)",
    "const cancelIfIdle = () =>",
    "disabled={busy}",
    "aria-busy={submitting}",
    "aria-busy={saving}",
    "Submitting…",
    "Updating…",
  ],
  "authentication prompt action locking and redaction"
);

requireIncludes(
  "src/components/ContextMenu.tsx",
  [
    "const [busyIndex, setBusyIndex] = useState<number | null>(null)",
    "await item.onClick();",
    "toastError(error",
    "menu.getBoundingClientRect()",
    "aria-busy={busyIndex !== null}",
    "Working…",
  ],
  "context-menu async action contract"
);

requireIncludes(
  "src/components/QuickConnectionDialog.tsx",
  [
    "const actionBusy = busy || keyPicking || testStatus === \"testing\"",
    "const closeIfIdle = () =>",
    "if (!canConnect || actionBusy) return;",
    "disabled={!canConnect||actionBusy}",
    "aria-busy={testStatus===\"testing\"}",
    "aria-busy={busy}",
    "const clearSecrets = () =>",
    "clearSecrets();",
    'aria-label="Close connection dialog"',
    "Browsing…",
  ],
  "New Connection serialized button actions"
);

requireExcludes(
  "src/components/QuickConnectionDialog.tsx",
  ["console.debug(", "messageOf(error)"],
  "raw quick-connect diagnostics"
);

requireExcludes(
  "src/components/SiteManagerDialog.tsx",
  ["console.debug("],
  "raw site-manager connection diagnostics"
);

// Destructive dialogs must await the actual backend operation. Discarding
// promises (void delete...) made ConfirmModal close immediately, hid retryable
// failures and re-enabled controls while a deletion was still pending.
for (const [file, contract, discarded] of [
  ["src/components/SiteManagerDialog.tsx", "onConfirm={remove}", "onConfirm={() => void remove()}"],
  ["src/components/FindDuplicates.tsx", "onConfirm={deleteSelected}", "void deleteSelected();"],
  ["src/components/DiskUsage.tsx", "onConfirm={() => removeNode(confirmDel)}", "void removeNode(n);"],
  ["src/components/SnippetsPanel.tsx", "onConfirm={() => remove(deleting.id)}", "void remove(deleting.id);"],
]) {
  requireIncludes(file, [contract], "awaitable destructive confirmation callback");
  requireExcludes(file, [discarded], "fire-and-forget destructive confirmation");
}
requireIncludes("src/components/FindDuplicates.tsx", [
  'e.key === "Escape" && !confirming && !deleting',
  "}, [close, confirming, deleting]);",
], "destructive duplicate delete must not be dismissed by parent Escape");

requireIncludes("src/components/SiteManagerDialog.tsx", [
  "const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null)",
  "setConfirmDeleteId(selected.id)",
  "profiles.find((profile) => profile.id === confirmDeleteId)",
  "await deleteProfile(deletionTarget.id);",
  "message={`Delete “${deletionTarget.name}”",
  "onClose={() => setConfirmDeleteId(null)}",
], "Site deletion must be pinned to the originally confirmed profile ID");

const siteDeleteSource = read("src/components/SiteManagerDialog.tsx")
  .split("const remove = async () => {")[1]?.split("  const exportSites =")[0] ?? "";
if (!siteDeleteSource.includes("await deleteProfile(deletionTarget.id);") ||
    /catch\s*\(/.test(siteDeleteSource)) {
  failures.push("Site deletion errors must reject to ConfirmModal so the user can retry.");
}

requireIncludes(
  "src/components/SiteManagerDialog.tsx",
  [
    "const closeIfIdle = () => {",
    "onClose: closeIfIdle",
    "const actionRef = useRef<Action>(null);",
    "if (actionRef.current) return false;",
    "actionRef.current = next;",
    "actionRef.current = null;",
    "if (editing || actionRef.current) {",
    "Save or cancel changes before selecting a different site.",
    "const selected = editing",
    "profiles.find((profile) => profile.id === draft?.id)",
    "setDraft({ ...selected });",
    "setEditing(false);",
    "setRevealedPasswordId(null);",
    "Cancel",
    'title={editing ? "Save or cancel changes before leaving this site." : undefined}',
    'disabled={Boolean(action) || editing}',
  ],
  "site editor prevents lost drafts on row changes, filters or Escape"
);


// The synchronous ref is authoritative before React publishes action state.
const siteSource = read("src/components/SiteManagerDialog.tsx");
const siteSelection = siteSource.split("const select = (id: string) => {")[1]?.split("const startEdit =")[0] ?? "";
const siteClose = siteSource.split("const closeIfIdle = () => {")[1]?.split("useDialog(")[0] ?? "";
const siteBegin = siteSource.split("const beginAction =")[1]?.split("const endAction =")[0] ?? "";
const siteEnd = siteSource.split("const endAction =")[1]?.split("const [confirmDeleteId")[0] ?? "";
const before = (source, guard, operation) => source.includes(guard) &&
  source.includes(operation) && source.indexOf(guard) < source.indexOf(operation);
if (!before(siteSelection, "if (editing || actionRef.current) {", "setSelectedId(id);") ||
    !before(siteSelection, "if (editing || actionRef.current) {", "setDraft(profile ? { ...profile } : null);") ||
    !before(siteClose, "if (actionRef.current) return;", "onClose();") ||
    !before(siteClose, "if (editing) {", "onClose();") ||
    !before(siteBegin, "if (actionRef.current) return false;", "actionRef.current = next;") ||
    !before(siteBegin, "actionRef.current = next;", "setAction(next);") ||
    !before(siteEnd, "actionRef.current = null;", "setAction(null);")) {
  failures.push("Site editor: synchronous action ownership must protect selection, drafts and closing.");
}

requireIncludes(
  "src/stores/transfersStore.ts",
  [
    "await start(item, policy);",
    "existing.set(destinationKey(name), {",
    "existing.get(destinationKey(name))",
    "reservedNames.has(destinationKey(name))",
    'side === "local"',
    'navigator.userAgent.includes("Windows")',
    "same basename in one batch",
  ],
  "batch destination reservation"
);

requireIncludes(
  "packages/file-ui/src/components/FilePane.tsx",
  [
    "const listingRequestId = useRef(0);",
    "const requestId = ++listingRequestId.current;",
    "if (requestId !== listingRequestId.current) return;",
    "if (requestId === listingRequestId.current)",
    "setEntries([]);",
    "setSelected(new Set());",
    "++listingRequestId.current;",
  ],
  "latest-directory-wins navigation and old-row action invalidation"
);

requireIncludes(
  "src/stores/connectionsStore.ts",
  [
    "focusIntentSerial",
    "profileLoadSerial",
    "healthCheckSerial",
    "if (request !== profileLoadSerial) return;",
    "const shouldFocus = intent === focusIntentSerial;",
    "if (shouldFocus) syncBridgeActiveSession(sessionId);",
    "desiredBridgeSession",
    "bridgeSyncActive",
  ],
  "connection focus, profile refresh, health and bridge race guards"
);

requireIncludes(
  "src/stores/transfersStore.ts",
  [
    "activeCount: number;",
    "countActiveTransfers(",
    "Number(isActiveTransfer(state.byId[t.id]))",
    "activeCount: countActiveTransfers(byId)",
    "activeCount: countActiveTransfers(next)",
  ],
  "stable activity counter on every transfer-state mutation"
);

for (const pane of [
  "src/components/FileBrowser.tsx",
  "src/components/DualPaneBrowser.tsx",
]) {
  requireIncludes(pane, ["useTransfers((s) => s.activeCount)"], "stable activity selector");
  requireExcludes(pane, ["Object.values(s.byId).filter("], "O(n) transfer-progress selector");
}

requireIncludes(
  "src-tauri/src/remotefs/local.rs",
  [
    "fn rename_local_noreplace(",
    "libc::RENAME_NOREPLACE",
    "FileSystem::MoveFileW",
    "libc::O_NOFOLLOW",
    "file.set_permissions(",
    "rename_never_replaces_an_existing_file",
    "rename_never_overwrites_a_dangling_symlink",
  ],
  "atomic local destination preservation across Windows/Linux and Linux descriptor-only chmod"
);

requireIncludes(
  "src/stores/syncStore.ts",
  [
    "const pairs = await ipc.folderSyncUpsert(pair);",
    "throw error;",
    'toastError(error, "Couldn\'t load Sync & Backup")',
  ],
  "sync mutation failure propagation"
);

requireIncludes(
  "src/components/SyncSettings.tsx",
  [
    'pair.state === "error"',
    "Virtual folder unavailable — resolve the error first",
    "On-demand unavailable",
  ],
  "unsupported Cloud Filter root status and safe action gating"
);

requireIncludes(
  "src/components/SyncSettings.tsx",
  [
    "if (!canSubmit || busy) return;",
    'toastError(error, "Couldn\'t create sync pair")',
    'placeholder="Local folder path"',
    'placeholder="Remote folder path"',
    "aria-busy={busy}",
  ],
  "cross-platform sync form failure handling"
);

requireExcludes(
  "src/components/SyncSettings.tsx",
  ["console.warn(", "C:\\\\path\\\\to\\\\folder"],
  "raw diagnostics or Windows-only sync hint"
);

requireIncludes(
  "scripts/init-icons.mjs",
  [
    "fileURLToPath(import.meta.url)",
    "Required production icon missing:",
    "Production desktop icons verified.",
    "<title>Ghost FTP</title>",
  ],
  "fail-closed production desktop assets"
);

requireExcludes(
  "scripts/init-icons.mjs",
  ["makePng", "placeholder icon", "file-ssh placeholder"],
  "generated fallback branding"
);

requireIncludes(
  "src/App.tsx",
  [
    'import { messageOf, toastError } from "./lib/errors";',
    'console.error("Couldn\'t initialize Sync & Backup", messageOf(error));',
    'toastError(error, "Couldn\'t initialize Sync & Backup");',
    'console.error("Couldn\'t initialize transfer activity", messageOf(error));',
    'toastError(error, "Couldn\'t register deep-link handler");',
  ],
  "redacted application initialization failures"
);

requireExcludes(
  "src/App.tsx",
  [
    'toast.error("Couldn\'t initialize Sync & Backup", String(error))',
    'toast.error("Couldn\'t initialize application settings", String(error))',
    'toast.error("Couldn\'t initialize transfer activity", String(error))',
    'toast.error("Couldn\'t register deep-link handler", String(error))',
    'console.error("Couldn\'t initialize app updates", error)',
  ],
  "raw application initialization errors"
);

for (const storeFile of [
  "src/stores/searchStore.ts",
  "src/stores/dedupeStore.ts",
  "src/stores/diskScanStore.ts",
]) {
  requireIncludes(
    storeFile,
    ["messageOf(error)", "toastError(error"],
    "redacted async store failures"
  );
  requireExcludes(
    storeFile,
    ["String(error)", "String(e)"],
    "raw async store failures"
  );
}

for (const storeFile of [
  "src/stores/bridgeStore.ts",
  "src/stores/skillsStore.ts",
  "src/stores/snippetsStore.ts",
]) {
  requireIncludes(
    storeFile,
    ["messageOf(", "toastError("],
    "redacted Agent Bridge async failures"
  );
  requireExcludes(
    storeFile,
    ["String(error)", "String(e)"],
    "raw Agent Bridge async failures"
  );
}

requireIncludes(
  "src/stores/bindingsStore.ts",
  ['import { messageOf } from "@/lib/errors";', "messageOf(error)"],
  "redacted shortcut persistence diagnostics"
);

requireExcludes(
  "src/stores/bindingsStore.ts",
  ["String(error)", "String(e)"],
  "raw shortcut persistence failures"
);

requireIncludes(
  "src/lib/secretMigration.ts",
  ['import { messageOf } from "@/lib/errors";', "messageOf(error)"],
  "redacted settings migration diagnostics"
);

requireExcludes(
  "src/lib/secretMigration.ts",
  ['console.warn("Couldn\'t apply Ghost FTP settings default migrations", error)', 'console.warn("Couldn\'t migrate legacy Ghost FTP settings", error)'],
  "raw settings migration diagnostics"
);

requireIncludes(
  "src/stores/editorStore.ts",
  [
    "let listenerSetup: Promise<void> | null = null;",
    "if (listenerSetup) return listenerSetup;",
    "listenerSetup = setup;",
    "if (listenerSetup === setup) listenerSetup = null;",
    "unlistenSaved();",
  ],
  "single-flight editor save/error listeners with safe retry after failure"
);

for (const storeFile of [
  "src/stores/diffStore.ts",
  "src/stores/editorStore.ts",
]) {
  requireIncludes(
    storeFile,
    ["messageOf(", "toastError("],
    "redacted user-visible store failures"
  );
  requireExcludes(
    storeFile,
    ["String(error)", "String(e)"],
    "raw user-visible store failures"
  );
}

requireIncludes(
  "src/components/HostKeyModal.tsx",
  ["pendingRequestRef.current", "q.filter((item) => item.requestId !== requestId)", "checked={verifiedMismatch}", "disabled={unsafeDecisionDisabled}", "key={current.requestId}"],
  "single-flight SSH host verification and explicit changed-key acknowledgement"
);

requireIncludes(
  "packages/file-ui/src/components/FilePane.tsx",
  ["sourceSessionId: sessionId", "Array.isArray(drag.entries)", "onDrop?.(drag.entries, drag.sourceSessionId)"],
  "defensive file drop payload verification and source-session identity"
);
requireIncludes(
  "src/components/DualPaneBrowser.tsx",
  ["sourceSessionId !== LOCAL_SESSION", "sourceSessionId !== activeSessionId"],
  "cross-pane transfers reject stale source sessions"
);

for (const componentFile of [
  "src/components/HostKeyModal.tsx",
  "src/components/AgentBridge.tsx",
  "src/components/SkillsPanel.tsx",
]) {
  requireIncludes(
    componentFile,
    ["toastError("],
    "redacted component failures"
  );
  requireExcludes(
    componentFile,
    ["String(error)", "String(e)"],
    "raw component failures"
  );
}

requireIncludes(
  "src/components/Settings.tsx",
  ['import { messageOf, toastError } from "@/lib/errors";', "setError(messageOf(reason))"],
  "redacted Settings diagnostics"
);
requireExcludes(
  "src/components/Settings.tsx",
  ["error instanceof Error?error.message:String(error)"],
  "raw Settings diagnostics"
);

for (const componentFile of [
  "src/components/SyncDialog.tsx",
  "src/components/ImportDialog.tsx",
]) {
  requireIncludes(
    componentFile,
    ["messageOf("],
    "redacted dialog failures"
  );
  requireExcludes(
    componentFile,
    ["String(error)", "String(e)"],
    "raw dialog failures"
  );
}

requireIncludes(
  "src/components/TitleBar.tsx",
  [
    'import { createPortal } from "react-dom"',
    "const moreMenuRef = useRef<HTMLDivElement>(null)",
    "createPortal(",
    "document.body",
    'style={{ position: "fixed"',
    "const disconnectActive = () =>",
    'toastError(error, "Couldn\'t disconnect from the active site")',
    'label="Disconnect" onClick={disconnectActive}',
  ],
  "Title bar overflow and disconnect failure-handling contract"
);

requireIncludes(
  "src/components/Settings.tsx",
  [
    'type SettingsAsyncMutation = "reset" | "notifications" | "shell"',
    "const asyncMutationInFlight = useRef(false)",
    "if (asyncMutationInFlight.current) return;",
    'runSettingsAsyncMutation("reset"',
    'runMutation("notifications"',
    "disabled={asyncMutation !== null}",
    "aria-busy={asyncMutation !== null}",
  ],
  "Settings async mutation serialization"
);

requireIncludes(
  "src/stores/settingsStore.ts",
  [
    "let settingsPersistenceTail: Promise<void> = Promise.resolve()",
    "let transferEngineSettingsTail: Promise<void> = Promise.resolve()",
    "function enqueueSettingsPersistence<T>(task: () => Promise<T>): Promise<T>",
    "function enqueueTransferEngineSettings(task: () => Promise<void>): Promise<void>",
    "const durableSettings = structuredClone(initial)",
    "const settingsMutationRevision = new Map<keyof PersistedSettings, number>()",
    "function rememberDurableSetting<K extends keyof PersistedSettings>(",
    "function mutateLiveTransferSetting<K extends keyof PersistedSettings>(",
    "rollbackValue = await persistence;",
    "if (settingsMutationRevision.get(key) !== revision) return;",
    "await persistKey(key, rollbackValue);",
    "await applyNative(rollbackValue);",
    "await enqueueSettingsPersistence(async () => {",
    "rememberDurableSetting(key, previous[key]);",
    "await applyTransferEngineSnapshot(previous);",
    '"transferConcurrency",',
    '"maxRetryAttempts",',
    '"transferThrottleKbps",',
    '"deltaSync",',
    "async function applyTransferEngineSnapshot(snapshot: PersistedSettings): Promise<void>",
  ],
  "transactional Settings persistence and live transfer-engine serialization"
);

requireIncludes(
  "src/components/SyncSettings.tsx",
  [
    'const [mutating, setMutating] = useState<"toggle" | "sync" | "remove" | null>(null)',
    "const mutationInFlight = useRef(false)",
    "if (mutationInFlight.current) return;",
    "mutationInFlight.current = true;",
    "mutationInFlight.current = false;",
    'runPairMutation("sync"',
    'runPairMutation("toggle"',
    'runPairMutation("remove"',
    "aria-busy={mutating !== null || freeing}",
    "disabled={mutating !== null || freeing}",
    "disabled?: boolean",
  ],
  "sync-pair mutation serialization"
);

requireIncludes(
  "src/components/AgentBridge.tsx",
  ["export function AgentBridgeHost()", "const pending = approvals[0];", 'onDeny={() => respond(pending.requestId, "deny")}'],
  "approval-only bridge host, without retired command-line helper UI"
);

requireIncludes(
  "src-tauri/src/commands.rs",
  [
    "struct WipeOnDrop(String)",
    "let mut bytes = std::mem::take(&mut self.0).into_bytes();",
    "bytes.fill(0);",
    "let password = WipeOnDrop::new(password);",
    "let token = WipeOnDrop::new(token);",
    "let auth_header = WipeOnDrop::new(format!(\"Authorization: Bearer {}\", token.as_str()));",
    'last_err = format!(\"{} exited with {}\", bin, output.status);',
    "let value = WipeOnDrop::new(value);",
  ],
  "command-layer secret lifetime hardening"
);

requireExcludes(
  "src-tauri/src/commands.rs",
  ["String::from_utf8_lossy(&output.stderr)", '&format!(\"Authorization: Bearer {token}\")'],
  "credential-bearing child-process diagnostics"
);


requireIncludes(
  "src/components/TransferCenterParts.tsx",
  [
    "event.stopPropagation(); onPauseResume();",
    "event.stopPropagation(); onRetry();",
    "event.stopPropagation(); onCancel();",
    "disabled={!pausable || busy}",
    "disabled={!retryable || busy}",
    "disabled={!cancelable || busy}",
    "aria-busy={busy}",
  ],
  "isolated transfer-row button safety contracts"
);
requireIncludes(
  "src/components/TransferCenterDialog.tsx",
  [
    "const backendActionInFlight = useRef(new Set<string>())",
    "if (backendActionInFlight.current.has(key)) return;",
    "backendActionInFlight.current.add(key);",
    "backendActionInFlight.current.delete(key);",
    'backendActionBusy.has("queue")',
    'backendActionBusy.has(`transfer:${transfer.id}`)',
    "role=\"menuitem\"",
    'disabled={!scheduleReady || scheduleSaving || scheduleOutcome === "claimed" || (!scheduleArmed &&',
    'selected.status !== "error" && selected.status !== "canceled" && selected.status !== "done"',
    "void disarmSchedule();",
    'void armSchedule(selected.id, selected.status === "done");',
    "Schedule & Replace",
    "Export History…",
    "void exportTransferHistory();",
    "const count = await exportHistory(path);",
  ],
  "serialized queue and scheduler backend contracts"
);

requireIncludes(
  "src/components/ContextMenu.tsx",
  [
    "const busyRef = useRef(false)",
    "if (!item.onClick || item.disabled || busyRef.current) return;",
    "busyRef.current = true;",
    "busyRef.current = false;",
    "useLayoutEffect(() => {",
    "menu.getBoundingClientRect()",
    'window.addEventListener("resize", positionWithinViewport)',
    "new ResizeObserver(positionWithinViewport)",
    'maxHeight: "calc(100vh - 16px)"',
    'maxWidth: "calc(100vw - 16px)"',
    "overflow-y-auto",
    "min-w-0 flex-1 break-words",
  ],
  "adaptive context menu bounds and single-flight file actions"
);

if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}

console.log("Interaction hardening contract OK");
