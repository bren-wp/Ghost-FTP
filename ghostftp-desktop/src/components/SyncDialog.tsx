import { useId, useRef, useState } from "react";
import {
  ArrowRightLeft,
  ArrowRight,
  ArrowLeft,
  RefreshCw,
  Trash2,
  Loader2,
  AlertTriangle,
  Plus,
  Pencil,
  Maximize2,
  Folder,
} from "lucide-react";
import { ipc } from "@/lib/ipc";
import { useConnections } from "@/stores/connectionsStore";
import { useLayout } from "@/stores/layoutStore";
import { useDialog } from "@/hooks/useDialog";
import type {
  SyncDirection,
  SyncPlan,
  SyncReason,
  SyncStrategy,
  ThreeWayPreview,
  ThreeWayDecision,
  RestoreChoice,
} from "@/lib/types";
import { cn } from "@/lib/cn";
import { messageOf } from "@/lib/errors";

interface Props {
  localPath: string;
  remotePath: string;
  onClose: () => void;
}

/// Pick direction + strategy → compute plan → preview → execute. Execution
/// reuses the existing TransferManager so progress lands in the same queue
/// the user already knows.
export function SyncDialog({ localPath, remotePath, onClose }: Props) {
  const sessionId = useConnections((s) => s.activeSessionId);
  const activeProfile = useConnections((s) =>
    s.profiles.find((p) => p.id === s.activeProfileId)
  );
  const openDialog = useLayout((s) => s.openDialog);

  const [direction, setDirection] = useState<SyncDirection>("localToRemote");
  const [strategy, setStrategy] = useState<SyncStrategy>("additive");
  const [plan, setPlan] = useState<SyncPlan | null>(null);
  const [comparison, setComparison] = useState<{
    sessionId: string;
    localPath: string;
    remotePath: string;
    result: ThreeWayPreview;
  } | null>(null);
  const [baselineSaved, setBaselineSaved] = useState<{
    sessionId: string;
    localPath: string;
    remotePath: string;
  } | null>(null);
  const [planning, setPlanning] = useState(false);
  const requestInFlight = useRef(false);
  const [executing, setExecuting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const closeIfIdle = () => {
    if (!requestInFlight.current) onClose();
  };
  useDialog(panelRef, { onClose: closeIfIdle });

  // The remote pane can be browsing into a path that doesn't make sense as
  // a sync root (e.g. an object-store flat prefix). We don't gate on that
  // here — the planner returns an empty list and the user sees the result.

  const currentPlan = plan && plan.previewSessionId === sessionId &&
    plan.localRoot === localPath && plan.remoteRoot === remotePath &&
    plan.direction === direction && plan.strategy === strategy ? plan : null;

  const currentComparison = comparison &&
    comparison.sessionId === sessionId &&
    comparison.localPath === localPath &&
    comparison.remotePath === remotePath ? comparison.result : null;

  const compareFolders = async () => {
    if (!sessionId || requestInFlight.current) return;
    requestInFlight.current = true;
    setPlanning(true);
    setError(null);
    setPlan(null);
    setComparison(null);
    setBaselineSaved(null);
    try {
      const result = await ipc.syncThreeWayPreview(sessionId, localPath, remotePath);
      setComparison({ sessionId, localPath, remotePath, result });
    } catch (e) {
      setError(messageOf(e));
    } finally {
      requestInFlight.current = false;
      setPlanning(false);
    }
  };

  const saveBaseline = async () => {
    if (!sessionId || !currentComparison || requestInFlight.current ||
      Object.keys(currentComparison.decisions).length !== 0) return;
    requestInFlight.current = true;
    setPlanning(true);
    setError(null);
    setBaselineSaved(null);
    try {
      await ipc.syncThreeWayCheckpoint(sessionId, localPath, remotePath, currentComparison.fingerprint);
      setComparison(null);
      setBaselineSaved({ sessionId, localPath, remotePath });
    } catch (e) {
      setError(messageOf(e));
      setComparison(null);
    } finally {
      requestInFlight.current = false;
      setPlanning(false);
    }
  };

  const downloadMissing = async (resolutions?: Record<string, RestoreChoice>) => {
    if (!sessionId || !currentComparison || requestInFlight.current) return;
    if (resolutions ? !currentComparison.canRestoreReviewed :
      !(currentComparison.canDownloadMissing || currentComparison.canSyncMissingBoth)) return;
    requestInFlight.current = true;
    setExecuting(true);
    setError(null);
    setBaselineSaved(null);
    try {
      await ipc.syncThreeWayDownloadMissing(sessionId, localPath, remotePath, currentComparison.fingerprint, resolutions);
      setBaselineSaved({ sessionId, localPath, remotePath });
    } catch (e) {
      setError(messageOf(e));
    } finally {
      setComparison(null);
      setExecuting(false);
      requestInFlight.current = false;
    }
  };

  const computePlan = async () => {
    if (!sessionId || requestInFlight.current) return;
    requestInFlight.current = true;
    setPlanning(true);
    setError(null);
    setPlan(null);
    setComparison(null);
    setBaselineSaved(null);
    try {
      const result = await ipc.syncPlan(
        sessionId,
        localPath,
        remotePath,
        direction,
        strategy
      );
      setPlan(result);
    } catch (e) {
      setError(messageOf(e));
    } finally {
      requestInFlight.current = false;
      setPlanning(false);
    }
  };

  const execute = async () => {
    if (!sessionId || !currentPlan || requestInFlight.current) return;
    requestInFlight.current = true;
    setExecuting(true);
    setError(null);
    try {
      await ipc.syncExecute(sessionId, currentPlan);
      onClose();
      openDialog("transferCenter");
    } catch (e) {
      setError(messageOf(e));
      setPlan(null);
      setExecuting(false);
    } finally {
      requestInFlight.current = false;
    }
  };

  const totalOps =
    (currentPlan?.copies.length ?? 0) + (currentPlan?.deletes.length ?? 0);

  return (
    <div className="fixed inset-0 z-modal flex items-center justify-center bg-black/60 backdrop-blur-sm">
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="anim-modal flex max-h-[88vh] w-[40rem] max-w-[92vw] flex-col overflow-hidden rounded-xl border border-border bg-bg-panel shadow-elev-3"
      >
        <div className="flex items-center gap-2 border-b border-border bg-bg-subtle px-4 py-3">
          <ArrowRightLeft size={14} className="text-accent" />
          <span id={titleId} className="text-sm font-semibold">Sync directory</span>
          {activeProfile && (
            <span className="text-[11px] text-text-dim">
              · {activeProfile.name}
            </span>
          )}
          <div className="flex-1" />
          <button
            onClick={closeIfIdle}
            disabled={planning || executing}
            className="rounded-md px-2 py-0.5 text-[11px] text-text-muted hover:bg-bg-hover hover:text-text"
          >
            Close
          </button>
        </div>

        <div className="space-y-3 px-4 py-3">
          <PathBar localPath={localPath} remotePath={remotePath} direction={direction} />

          <div className="grid grid-cols-2 gap-2">
            <div>
              <div className="mb-1 text-[10px] uppercase tracking-wider text-text-muted">
                Direction
              </div>
              <div className="grid grid-cols-2 gap-1 rounded-md border border-border bg-bg-subtle p-1">
                <DirectionButton
                  active={direction === "localToRemote"}
                  disabled={planning || executing}
                  onClick={() => {
                    if (!requestInFlight.current) {
                      setDirection("localToRemote");
                      setPlan(null);
                    }
                  }}
                  icon={<ArrowRight size={12} />}
                  label="Local → Remote"
                />
                <DirectionButton
                  active={direction === "remoteToLocal"}
                  disabled={planning || executing}
                  onClick={() => {
                    if (!requestInFlight.current) {
                      setDirection("remoteToLocal");
                      setPlan(null);
                    }
                  }}
                  icon={<ArrowLeft size={12} />}
                  label="Remote → Local"
                />
              </div>
            </div>
            <div>
              <div className="mb-1 text-[10px] uppercase tracking-wider text-text-muted">
                Strategy
              </div>
              <div className="grid grid-cols-2 gap-1 rounded-md border border-border bg-bg-subtle p-1">
                <DirectionButton
                  active={strategy === "additive"}
                  disabled={planning || executing}
                  onClick={() => {
                    if (!requestInFlight.current) {
                      setStrategy("additive");
                      setPlan(null);
                    }
                  }}
                  icon={<Plus size={12} />}
                  label="Additive"
                  hint="copy only"
                />
                <DirectionButton
                  active={strategy === "mirror"}
                  disabled={planning || executing}
                  onClick={() => {
                    if (!requestInFlight.current) {
                      setStrategy("mirror");
                      setPlan(null);
                    }
                  }}
                  icon={<Trash2 size={12} />}
                  label="Mirror"
                  hint="includes deletes"
                  danger
                />
              </div>
            </div>
          </div>

          {strategy === "mirror" && (
            <div className="flex items-start gap-2 rounded-md border border-danger/30 bg-danger-soft/60 px-2.5 py-2 text-[11.5px] text-text-muted">
              <AlertTriangle size={12} className="mt-0.5 shrink-0 text-danger" />
              Mirror deletes files on the destination that don't exist on the
              source. Review the plan before executing.
            </div>
          )}

          <div className="flex flex-wrap justify-end gap-2">
            {["ftp", "ftps", "sftp"].includes(activeProfile?.protocol ?? "") && (
              <button
                onClick={compareFolders}
                disabled={!sessionId || planning || executing}
                className="flex items-center gap-1.5 rounded-md border border-border bg-bg-subtle px-2.5 py-1.5 text-[12px] hover:bg-bg-hover disabled:opacity-40"
              >
                <ArrowRightLeft size={12} />
                Compare both folders
              </button>
            )}
            <button
              onClick={computePlan}
              disabled={!sessionId || planning || executing}
              className="flex items-center gap-1.5 rounded-md border border-border bg-bg-subtle px-2.5 py-1.5 text-[12px] hover:bg-bg-hover disabled:opacity-40"
            >
              {planning ? (
                <Loader2 size={12} className="animate-spin" />
              ) : (
                <RefreshCw size={12} />
              )}
              {currentPlan ? "Re-plan" : "Plan"}
            </button>
          </div>
        </div>

        {error && (
          <div className="mx-4 mb-3 flex items-start gap-2 rounded-md border border-danger/30 bg-danger-soft px-2.5 py-2 text-[11.5px]">
            <AlertTriangle size={12} className="mt-0.5 shrink-0 text-danger" />
            <span className="break-all">{error}</span>
          </div>
        )}

        {currentPlan && (
          <PlanSummary plan={currentPlan} />
        )}

        {currentComparison && (
          <ThreeWaySummary key={currentComparison.fingerprint} preview={currentComparison} onSave={saveBaseline} onDownload={downloadMissing} busy={planning || executing} />
        )}
        {baselineSaved && !comparison &&
          baselineSaved.sessionId === sessionId &&
          baselineSaved.localPath === localPath &&
          baselineSaved.remotePath === remotePath && (
          <div role="status" className="mx-4 mb-3 text-xs text-success">
            Common baseline saved.
          </div>
        )}

        <div className="mt-auto flex items-center justify-between gap-2 border-t border-border bg-bg-subtle px-4 py-3 text-[11px] text-text-dim">
          <span>
            {currentPlan
              ? `${currentPlan.copies.length} copies · ${currentPlan.deletes.length} deletes · ${fmtBytes(currentPlan.totalBytes)}`
              : "Nothing planned yet."}
          </span>
          <div className="flex items-center gap-2">
            <button
              onClick={closeIfIdle}
            disabled={planning || executing}
              className="rounded-md border border-border bg-bg-panel px-3 py-1.5 text-xs hover:bg-bg-hover"
            >
              Cancel
            </button>
            <button
              onClick={execute}
              disabled={!currentPlan || totalOps === 0 || planning || executing}
              className="btn-accent flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium text-white disabled:opacity-40"
            >
              {executing ? (
                <Loader2 size={11} className="animate-spin" />
              ) : (
                <ArrowRightLeft size={11} />
              )}
              Execute{totalOps > 0 ? ` (${totalOps})` : ""}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

const comparisonLabels: Record<ThreeWayDecision, string> = {
  copyLocalToRemote: "Local → Remote",
  copyRemoteToLocal: "Remote → Local",
  reviewDeletion: "Review deletion",
  conflict: "Conflict",
};

function ThreeWaySummary({
  preview,
  onSave,
  onDownload,
  busy,
}: {
  preview: ThreeWayPreview;
  onSave: () => void;
  onDownload: (resolutions?: Record<string, RestoreChoice>) => void;
  busy: boolean;
}) {
  const entries = Object.entries(preview.decisions);
  const pageSize = 200;
  const [page, setPage] = useState(0);
  const [selected, setSelected] = useState<Record<string, RestoreChoice>>({});
  const restoreEntries = Object.entries(preview.restoreChoices);
  const allRestored = restoreEntries.length > 0 &&
    restoreEntries.every(([path, choice]) => Object.prototype.hasOwnProperty.call(selected, path) && selected[path] === choice);
  const pageCount = Math.max(1, Math.ceil(entries.length / pageSize));
  const start = page * pageSize;
  return (
    <div className="mx-4 mb-3 min-h-0 overflow-auto rounded-md border border-border bg-bg-subtle text-xs">
      <div className="space-y-2 border-b border-border p-3">
        <p>{preview.baselineRevision ? "Compared with saved baseline." : "No common baseline saved."}</p>
        <p className="text-text-muted">Files are not changed until you choose an action.</p>
        {preview.pendingJournalCount > 0 && (
          <p role="status" className="text-text-muted">
            {preview.pendingJournalCount} unfinished synchronization record(s) retained.
            Review the current comparison before continuing; previous transfers are not replayed.
          </p>
        )}
        {(preview.canDownloadMissing || preview.canSyncMissingBoth) && (
          <button
            onClick={() => onDownload()}
            disabled={busy}
            className="rounded-md border border-border bg-bg-panel px-3 py-1.5 hover:bg-bg-hover disabled:opacity-40"
          >
            {preview.canSyncMissingBoth
              ? "Synchronize missing files in both directions without replacing existing files"
              : "Download missing files without replacing existing files"}
          </button>
        )}
        {restoreEntries.length > 0 && (
          <>
            <p className="text-text-muted">Choose the surviving version to restore missing files. Skip leaves the conflict unresolved and does not change the baseline.</p>
            <button
              onClick={() => onDownload(Object.fromEntries(restoreEntries))}
              disabled={busy || !preview.canRestoreReviewed || !allRestored}
              className="rounded-md border border-border bg-bg-panel px-3 py-1.5 hover:bg-bg-hover disabled:opacity-40"
            >
              Restore reviewed files without replacement
            </button>
            {!preview.canRestoreReviewed && (
              <p className="text-text-muted">Other differences require resolution before this batch can be applied.</p>
            )}
          </>
        )}
        {entries.length === 0 && (
          <>
            <p>Both folders match.</p>
            <button
              onClick={onSave}
              disabled={busy}
              className="rounded-md border border-border bg-bg-panel px-3 py-1.5 hover:bg-bg-hover disabled:opacity-40"
            >
              Save common baseline
            </button>
          </>
        )}
      </div>
      {entries.slice(start, start + pageSize).map(([path, decision]) => (
        <Row key={path} dangerTone={decision === "conflict" || decision === "reviewDeletion"}>
          <span className="shrink-0">{comparisonLabels[decision]}</span>
          <code className="min-w-0 flex-1 break-all font-mono">{path}</code>
          {Object.prototype.hasOwnProperty.call(preview.restoreChoices, path) ? (
            <select
              aria-label={`Resolution for ${path}`}
              value={Object.prototype.hasOwnProperty.call(selected, path) ? selected[path] : "skip"}
              disabled={busy}
              onChange={(event) => {
                const choice = event.target.value;
                if (choice === "skip" || choice === preview.restoreChoices[path]) {
                  setSelected((previous) => ({ ...previous, [path]: choice as RestoreChoice }));
                }
              }}
              className="max-w-[9rem] rounded border border-border bg-bg-panel px-1 py-1"
            >
              <option value="skip">Skip</option>
              <option value={preview.restoreChoices[path]}>
                {preview.restoreChoices[path] === "keepLocal" ? "Keep Local" : "Keep Remote"}
              </option>
            </select>
          ) : (decision === "conflict" || decision === "reviewDeletion") && (
            <span className="text-text-muted">Unresolved · no safe replacement</span>
          )}
        </Row>
      ))}
      {entries.length > 0 && (
        <div className="sticky bottom-0 flex flex-wrap items-center justify-between gap-2 border-t border-border bg-bg-panel p-2 text-text-muted">
          <span><span>Differences:</span> <code>{start + 1}–{Math.min(start + pageSize, entries.length)} / {entries.length}</code></span>
          <div className="flex gap-2">
            <button type="button" disabled={busy || page === 0} onClick={() => setPage((p) => Math.max(0, p - 1))} className="rounded border border-border px-2 py-1 hover:bg-bg-hover disabled:opacity-40">Previous</button>
            <button type="button" disabled={busy || page + 1 >= pageCount} onClick={() => setPage((p) => Math.min(pageCount - 1, p + 1))} className="rounded border border-border px-2 py-1 hover:bg-bg-hover disabled:opacity-40">Next</button>
          </div>
        </div>
      )}
    </div>
  );
}

function PathBar({
  localPath,
  remotePath,
  direction,
}: {
  localPath: string;
  remotePath: string;
  direction: SyncDirection;
}) {
  const Arrow = direction === "localToRemote" ? ArrowRight : ArrowLeft;
  return (
    <div className="flex items-center gap-2 rounded-md border border-border bg-bg-subtle px-2.5 py-2">
      <PathCell label="Local" path={localPath} />
      <Arrow size={14} className="shrink-0 text-accent" />
      <PathCell label="Remote" path={remotePath} />
    </div>
  );
}

function PathCell({ label, path }: { label: string; path: string }) {
  return (
    <div className="min-w-0 flex-1">
      <div className="text-[9px] uppercase tracking-wider text-text-dim">
        {label}
      </div>
      <div className="flex items-center gap-1 truncate font-mono text-[11.5px]">
        <Folder size={10} className="shrink-0 text-text-dim" />
        <span className="truncate">{path}</span>
      </div>
    </div>
  );
}

function DirectionButton({
  active,
  onClick,
  icon,
  label,
  hint,
  danger,
  disabled,
}: {
  active: boolean;
  disabled: boolean;
  onClick: () => void;
  icon: React.ReactNode;
  label: string;
  hint?: string;
  danger?: boolean;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className={cn(
        "flex flex-col items-start rounded-sm px-2 py-1.5 text-left transition-colors disabled:opacity-40",
        active
          ? danger
            ? "bg-danger-soft text-text ring-1 ring-inset ring-danger/40"
            : "bg-accent-soft text-text ring-1 ring-inset ring-accent/40"
          : "text-text-muted hover:bg-bg-hover hover:text-text"
      )}
    >
      <span className="flex items-center gap-1 text-[11px] font-semibold">
        <span
          className={
            active ? (danger ? "text-danger" : "text-accent") : ""
          }
        >
          {icon}
        </span>
        {label}
      </span>
      {hint && <span className="text-[10px] text-text-dim">{hint}</span>}
    </button>
  );
}

function PlanSummary({ plan }: { plan: SyncPlan }) {
  const both = plan.copies.length > 0 && plan.deletes.length > 0;
  return (
    <div className="mx-4 mb-3 flex-1 overflow-hidden rounded-md border border-border bg-bg-subtle">
      {plan.copies.length === 0 && plan.deletes.length === 0 ? (
        <div className="px-4 py-10 text-center text-[12px] text-text-dim">
          Everything is already in sync.
        </div>
      ) : (
        <div className="max-h-[36vh] overflow-y-auto">
          {plan.copies.length > 0 && (
            <PlanSection
              title={`Copy (${plan.copies.length})`}
              icon={<ArrowRightLeft size={11} className="text-accent" />}
            >
              {plan.copies.slice(0, 200).map((c) => (
                <Row key={c.relative}>
                  <ReasonBadge reason={c.reason} />
                  <span className="min-w-0 flex-1 truncate font-mono">
                    {c.relative}
                  </span>
                  <span className="shrink-0 text-text-dim">
                    {fmtBytes(c.size)}
                  </span>
                </Row>
              ))}
              {plan.copies.length > 200 && (
                <Row>
                  <Maximize2 size={10} className="text-text-dim" />
                  <span className="text-text-dim">
                    …and {plan.copies.length - 200} more
                  </span>
                </Row>
              )}
            </PlanSection>
          )}
          {both && <div className="h-px bg-border" />}
          {plan.deletes.length > 0 && (
            <PlanSection
              title={`Delete (${plan.deletes.length})`}
              icon={<Trash2 size={11} className="text-danger" />}
            >
              {plan.deletes.slice(0, 200).map((d) => (
                <Row key={d.relative} dangerTone>
                  <Pencil size={10} className="text-danger" />
                  <span className="min-w-0 flex-1 truncate font-mono">
                    {d.relative}
                  </span>
                  <span className="shrink-0 text-text-dim">
                    {fmtBytes(d.size)}
                  </span>
                </Row>
              ))}
              {plan.deletes.length > 200 && (
                <Row>
                  <span className="text-text-dim">
                    …and {plan.deletes.length - 200} more
                  </span>
                </Row>
              )}
            </PlanSection>
          )}
        </div>
      )}
    </div>
  );
}

function PlanSection({
  title,
  icon,
  children,
}: {
  title: string;
  icon: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <>
      <div className="sticky top-0 z-sticky flex items-center gap-1.5 border-b border-border bg-bg-panel px-3 py-1.5 text-[11px] font-semibold uppercase tracking-wider text-text-muted">
        {icon}
        {title}
      </div>
      {children}
    </>
  );
}

function Row({
  children,
  dangerTone,
}: {
  children: React.ReactNode;
  dangerTone?: boolean;
}) {
  return (
    <div
      className={cn(
        "flex items-center gap-2 border-b border-border-subtle px-3 py-1 text-[11.5px]",
        dangerTone && "bg-danger-soft/20"
      )}
    >
      {children}
    </div>
  );
}

function ReasonBadge({ reason }: { reason: SyncReason }) {
  const label =
    reason === "missing"
      ? "new"
      : reason === "newer"
        ? "newer"
        : reason === "edited"
          ? "edited"
          : "size";
  const tone =
    reason === "missing" ? "bg-success/15 text-success" : "bg-accent-soft text-accent";
  return (
    <span
      className={cn(
        "rounded px-1.5 py-0 text-[9px] font-semibold uppercase tracking-wider",
        tone
      )}
    >
      {label}
    </span>
  );
}

function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024)
    return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}
