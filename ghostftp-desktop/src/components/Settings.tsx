import { useEffect, useRef, useState } from "react";
import {
  ChevronDown,
  Globe2,
  Keyboard,
  Monitor,
  RotateCcw,
  Settings2,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  TerminalSquare,
  Wifi,
  ArrowDownUp,
} from "lucide-react";
import {
  resetSettingsToDefaults,
  APP_THEMES,
  useSettings,
} from "@/stores/settingsStore";
import { APP_LANGUAGE_OPTIONS, getLocale, setLocale, type AppLocale } from "@/lib/i18n";
import { ipc } from "@/lib/ipc";
import { useBridge } from "@/stores/bridgeStore";
import { useConnections } from "@/stores/connectionsStore";
import type { AgentHostStatus, AgentPeerPermissions, ConnectionProfile, FtpNetworkDiagnostic } from "@/lib/types";
import { useDialog } from "@/hooks/useDialog";
import { requestDesktopNotificationPermission } from "@/lib/notifications";
import { SyncSettings } from "./SyncSettings";
import { messageOf, toastError } from "@/lib/errors";
import { toast } from "@/stores/toastStore";

interface Props { onClose: () => void; initialSection?: Section }
type Section = "appearance" | "language" | "transfers" | "connection" | "security" | "advanced" | "sync";
type SettingsAsyncMutation = "reset" | "notifications" | "shell";
type RunSettingsAsyncMutation = (
  kind: SettingsAsyncMutation,
  action: () => Promise<void>
) => Promise<void>;

const SECTION_DESCRIPTION: Record<Section, string> = {
  appearance: "Theme, density and file-browser layout.",
  language: "Choose the application language used throughout Ghost FTP.",
  transfers: "Transfer concurrency, speed limits, retries and resume behavior.",
  connection: "Reconnect, keep-alive and timeout behavior.",
  security: "Credentials, privacy and local history controls.",
  advanced: "Terminal options and keyboard shortcuts.",
  sync: "Create and manage real folder synchronization pairs.",
};

export function Settings({ onClose, initialSection = "appearance" }: Props) {
  const panelRef = useRef<HTMLDivElement>(null);
  const [section, setSection] = useState<Section>(initialSection);
  const syncOnly = initialSection === "sync";
  const [pendingLocale, setPendingLocale] = useState(getLocale());
  const setLocaleNow = (value: AppLocale) => {
    if (value === pendingLocale) return;
    setPendingLocale(value);
    setLocale(value);
  };
  const [asyncMutation, setAsyncMutation] = useState<SettingsAsyncMutation | null>(null);
  const asyncMutationInFlight = useRef(false);
  const runSettingsAsyncMutation: RunSettingsAsyncMutation = async (kind, action) => {
    if (asyncMutationInFlight.current) return;
    asyncMutationInFlight.current = true;
    setAsyncMutation(kind);
    try {
      await action();
    } finally {
      asyncMutationInFlight.current = false;
      setAsyncMutation(null);
    }
  };
  const done = () => {
    if (!asyncMutationInFlight.current) onClose();
  };
  const reset = () =>
    runSettingsAsyncMutation("reset", async () => {
      await resetSettingsToDefaults();
      if (pendingLocale !== "en") {
        setPendingLocale("en");
        setLocale("en");
      }
    });

  useDialog(panelRef, { onClose: done, trapFocus: false });

  return (
    <div className="ghost-workspace-view ghost-standalone-view bg-[#041425]" role="region" aria-label="Ghost FTP Preferences">
      <div ref={panelRef} className="ghost-preferences flex h-full w-full flex-col overflow-hidden bg-bg-panel">
        <fieldset
          disabled={asyncMutation !== null}
          aria-busy={asyncMutation !== null}
          className={`ghost-preferences-body ${syncOnly ? "" : "ghost-settings-premium-layout"} flex min-h-0 flex-1 flex-col border-0 p-0`}
        >
        {!syncOnly && (
          <nav aria-label="Preferences categories" className="ghost-preferences-nav ghost-settings-tabs flex shrink-0 items-center gap-1 overflow-x-auto border-b border-border bg-[#061a2d] px-3 py-2">
            <Nav section="appearance" current={section} set={setSection} icon={<Monitor/>} label="Appearance"/>
            <Nav section="language" current={section} set={setSection} icon={<Globe2/>} label="Language"/>
            <Nav section="transfers" current={section} set={setSection} icon={<ArrowDownUp/>} label="Transfers"/>
            <Nav section="connection" current={section} set={setSection} icon={<Wifi/>} label="Connection"/>
            <Nav section="security" current={section} set={setSection} icon={<ShieldCheck/>} label="Security"/>
            <Nav section="advanced" current={section} set={setSection} icon={<SlidersHorizontal/>} label="Advanced"/>
          </nav>
        )}

        <main className="flex min-h-0 min-w-0 flex-1 flex-col">
          <div className="ghost-preferences-heading flex h-[78px] shrink-0 items-center gap-3 border-b border-border px-5">
            <Settings2 size={28} className="text-accent"/>
            <div>
              <div className="text-[22px] font-semibold">{section === "sync" ? "Sync & Backup" : section.charAt(0).toUpperCase() + section.slice(1)}</div>
              <div className="text-[12px] text-text-muted">{SECTION_DESCRIPTION[section]}</div>
            </div>
          </div>
          <div className="ghost-preferences-content flex-1 overflow-y-auto p-4">

            {section === "appearance" && <AppearancePanel/>}
            {section === "language" && <LanguagePanel locale={pendingLocale} setLocale={setLocaleNow}/>} 
            {section === "transfers" && <TransfersPanel/>}
            {section === "connection" && <ConnectionPanel mutation={asyncMutation} runMutation={runSettingsAsyncMutation}/>} 
            {section === "security" && <SecurityPanel/>}
            {section === "advanced" && <AdvancedPanel/>} 
            {section === "sync" && <div className="mx-auto w-full max-w-5xl"><SyncSettings/></div>}
          </div>
          <div className="ghost-preferences-actions flex h-[58px] shrink-0 items-center border-t border-border bg-[#061a2d] px-4">
            {!syncOnly && <button className="ghost-mini-button" aria-busy={asyncMutation === "reset"} onClick={() => void reset()}><RotateCcw size={14}/> {asyncMutation === "reset" ? "Resetting…" : "Reset to Defaults"}</button>}
            <div className="flex-1"/>
            <button className="ghost-primary-button" onClick={done}>Done</button>
          </div>
        </main>
        </fieldset>
      </div>
    </div>
  );
}

function Card({ icon, title, subtitle, children }: { icon: React.ReactNode; title: string; subtitle: string; children: React.ReactNode }) {
  return <section className="rounded-lg border border-border bg-[#071f35] p-4 shadow-[inset_0_1px_0_rgba(255,255,255,.02)]"><div className="mb-3 flex items-center gap-2"><span className="text-accent">{icon}</span><div><div className="font-semibold text-accent">{title}</div><div className="text-[11px] text-text-muted">{subtitle}</div></div></div><div className="space-y-3">{children}</div></section>;
}

function LanguageCard({ locale, setLocale }: { locale: AppLocale; setLocale: (value: AppLocale) => void }) {
  const options = APP_LANGUAGE_OPTIONS.map(([value, label]) => [value, label] as [string, string]);
  return <Card icon={<Globe2 size={20}/>} title="Language" subtitle="Choose your preferred application language."><SelectRow label="Primary Language" value={locale} onChange={(value) => setLocale(value as AppLocale)} options={options}/><div className="text-[10px] text-text-dim">Language changes are saved immediately. English remains the primary fallback language.</div></Card>;
}
function AppearanceCard() {
  const s = useSettings();
  const themeOptions = APP_THEMES.map(
    (theme) => [theme.value, theme.label] as [string, string]
  );

  return (
    <Card icon={<Monitor size={20}/>} title="Appearance" subtitle="Personalize the look and feel of Ghost FTP.">
      <SelectRow
        label="Theme"
        value={s.appTheme}
        onChange={(value) => s.setAppTheme(value as typeof s.appTheme)}
        options={themeOptions}
      />
      <AccentRow value={s.accentColor} onChange={s.setAccentColor} />
      <SelectRow
        label="Interface Density"
        value={s.paneDensity}
        onChange={(value) => s.setPaneDensity(value as "comfortable" | "compact")}
        options={[
          ["comfortable", "Comfortable"],
          ["compact", "Compact"],
        ]}
      />
      <SelectRow
        label="File Browser"
        value={s.browserLayout}
        onChange={(value) => s.setBrowserLayout(value as "single" | "dual")}
        options={[
          ["dual", "Local + Remote (Dual Pane)"],
          ["single", "Server Focused"],
        ]}
      />
      <SelectRow
        label="File View"
        value={s.paneViewMode}
        onChange={(value) => s.setPaneViewMode(value as "list" | "details" | "grid")}
        options={[
          ["details", "Details"],
          ["list", "List"],
          ["grid", "Grid"],
        ]}
      />
      <ToggleRow
        label="Show hidden files"
        checked={s.showHiddenFiles}
        onChange={s.setShowHiddenFiles}
      />
      <ToggleRow
        label="Remote image previews"
        checked={s.remoteImagePreviews === "on"}
        onChange={(value) => s.setRemoteImagePreviews(value ? "on" : "off")}
      />
    </Card>
  );
}
function PerformanceCard() {
  const s = useSettings();
  return (
    <Card icon={<Sparkles size={20}/>} title="Performance" subtitle="Adjust transfer performance and resilience.">
      <RangeRow
        label="Concurrent Transfers"
        value={s.transferConcurrency}
        min={1}
        max={32}
        onChange={s.setTransferConcurrency}
      />
      <ToggleRow
        label="Adaptive concurrency"
        checked={s.adaptiveConcurrency}
        onChange={s.setAdaptiveConcurrency}
      />
      <div className="-mt-1 text-[10px] text-text-dim">
        Adjusts the active transfer limit on network retries, up to Concurrent Transfers.
      </div>
      <RangeRow
        label="Max Retry Attempts"
        value={s.maxRetryAttempts}
        min={0}
        max={8}
        onChange={s.setMaxRetryAttempts}
      />
      <NumberRow
        label="Speed Limit (KiB/s)"
        value={s.transferThrottleKbps}
        min={0}
        fallback={0}
        onChange={s.setTransferThrottleKbps}
      />
      <div className="-mt-1 text-[10px] text-text-dim">Use 0 for unlimited bandwidth.</div>
      <ToggleRow
        label="Delta synchronization"
        checked={s.deltaSync}
        onChange={s.setDeltaSync}
      />
    </Card>
  );
}
function TransfersCard() {
  const s = useSettings();
  return (
    <Card icon={<ArrowDownUp size={20}/>} title="Transfers" subtitle="Set default file-transfer behavior.">
      <SelectRow
        label="Overwrite Behavior"
        value={s.overwritePolicy}
        onChange={(v) => s.setOverwritePolicy(v as "overwrite" | "skip" | "rename")}
        options={[
          ["overwrite", "Overwrite"],
          ["rename", "Rename duplicate"],
          ["skip", "Skip existing"],
        ]}
      />
      <ToggleRow
        label="Prompt before overwrite"
        checked={s.promptOnOverwrite}
        onChange={s.setPromptOnOverwrite}
      />
      <TextRow
        label="Download Folder"
        value={s.defaultDownloadFolder}
        placeholder="System Downloads folder"
        onChange={s.setDefaultDownloadFolder}
      />
      <TextRow
        label="Default Editor"
        value={s.defaultEditor}
        placeholder="System default application"
        onChange={s.setDefaultEditor}
      />
    </Card>
  );
}
function TerminalCard() {
  const s = useSettings();
  return (
    <Card
      icon={<TerminalSquare size={20}/>}
      title="Terminal"
      subtitle="Tune the integrated SSH terminal for daily server work."
    >
      <SelectRow
        label="Terminal Theme"
        value={s.terminalTheme}
        onChange={(value) => s.setTerminalTheme(value as typeof s.terminalTheme)}
        options={[
          ["dark", "Dark"],
          ["light", "Light"],
          ["dracula", "Dracula"],
          ["solarized-dark", "Solarized Dark"],
          ["gruvbox-dark", "Gruvbox Dark"],
          ["onedark", "One Dark"],
          ["rosepine", "Rosé Pine"],
          ["everforest", "Everforest"],
        ]}
      />
      <NumberRow
        label="Font Size"
        value={s.terminalFontSize}
        min={8}
        max={32}
        fallback={13}
        onChange={s.setTerminalFontSize}
      />
      <TextRow
        label="Font Family"
        value={s.terminalFontFamily}
        placeholder="JetBrains Mono, Cascadia Code, monospace"
        onChange={s.setTerminalFontFamily}
      />
      <NumberRow
        label="Scrollback Lines"
        value={s.terminalScrollback}
        min={100}
        max={100000}
        fallback={5000}
        onChange={s.setTerminalScrollback}
      />
      <ToggleRow
        label="Copy selection automatically"
        checked={s.terminalCopyOnSelect}
        onChange={s.setTerminalCopyOnSelect}
      />
      <ToggleRow
        label="Inline command suggestions"
        checked={s.terminalSuggestions}
        onChange={s.setTerminalSuggestions}
      />
    </Card>
  );
}

function DesktopNotificationsToggle({
  mutation,
  runMutation,
}: {
  mutation: SettingsAsyncMutation | null;
  runMutation: RunSettingsAsyncMutation;
}) {
  const s = useSettings();
  const setEnabled = async (enabled: boolean) => {
    if (mutation !== null) return;
    if (!enabled) {
      s.setNotifications({ ...s.notifications, enabled: false });
      return;
    }
    await runMutation("notifications", async () => {
      const granted = await requestDesktopNotificationPermission();
      s.setNotifications({ ...s.notifications, enabled: granted });
      if (!granted) {
        toast.warning(
          "Desktop notifications remain off",
          "Ghost FTP did not receive notification permission from the operating system."
        );
      }
    });
  };
  return <ToggleRow label={mutation === "notifications" ? "Waiting for notification permission…" : "Desktop notifications"} checked={s.notifications.enabled} onChange={(v)=>void setEnabled(v)} locked={mutation !== null}/>;
}

function ConnectionCard({
  mutation,
  runMutation,
}: {
  mutation: SettingsAsyncMutation | null;
  runMutation: RunSettingsAsyncMutation;
}) {
  const s = useSettings();
  return (
    <Card icon={<Wifi size={20}/>} title="Connection" subtitle="Configure connection behavior and notifications.">
      <NumberRow
        label="Default SFTP Port"
        value={s.defaultPort}
        min={1}
        max={65535}
        fallback={22}
        onChange={s.setDefaultPort}
      />
      <DesktopNotificationsToggle mutation={mutation} runMutation={runMutation} />
      <ToggleRow
        label="Notify only when unfocused"
        checked={s.notifications.unfocusedOnly}
        onChange={(v) => s.setNotifications({ ...s.notifications, unfocusedOnly: v })}
      />
    </Card>
  );
}

/** The first stage of a real network configuration wizard. Direct saved-site
 * DNS/control/authentication/passive LIST checks only; no router changes. */
function NetworkDiagnosticsCard() {
  const [expanded, setExpanded] = useState(false);
  const [profiles, setProfiles] = useState<ConnectionProfile[]>([]);
  const [selected, setSelected] = useState("");
  const [running, setRunning] = useState(false);
  const [report, setReport] = useState<FtpNetworkDiagnostic | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void ipc.listProfiles().then((items) => {
      if (!active) return;
      const ftpSites = items.filter((item) => item.protocol === "ftp" || item.protocol === "ftps");
      setProfiles(ftpSites);
      setSelected((previous) => previous || ftpSites[0]?.id || "");
    }).catch((reason) => {
      if (active) setError(messageOf(reason));
    });
    return () => { active = false; };
  }, []);

  const run = async () => {
    if (!selected || running) return;
    setRunning(true);
    setReport(null);
    setError(null);
    try {
      setReport(await ipc.diagnoseFtpConnection(selected));
    } catch (reason) {
      setError(messageOf(reason));
    } finally {
      setRunning(false);
    }
  };

  const stages: Array<[string, keyof Pick<FtpNetworkDiagnostic, "dns" | "control" | "authentication" | "data">]> = [
    ["DNS resolution", "dns"],
    ["TCP control connection", "control"],
    ["Login and TLS negotiation", "authentication"],
    ["Passive directory data channel", "data"],
  ];

  return (
    <Card icon={<Wifi size={20} />} title="Network Configuration" subtitle="Read-only FTP / FTPS connectivity diagnostics.">
      <button
        type="button"
        className="ghost-mini-button"
        onClick={() => setExpanded((value) => !value)}
        aria-expanded={expanded}
      >
        {expanded ? "Hide diagnostics" : "Open network diagnostics"}
        <ChevronDown size={13} aria-hidden="true" />
      </button>
      {expanded && (
        <div className="space-y-3">
          <p className="text-[11px] text-text-muted">
            Tests the selected saved site directly. No changes to firewall, router,
            proxy, or saved credentials. Active FTP and external NAT are not tested.
          </p>
          <label className="block text-[12px] text-text">
            Saved FTP/FTPS site
            <select
              value={selected}
              disabled={running}
              onChange={(event) => { setSelected(event.target.value); setReport(null); }}
              className="mt-1 w-full rounded-md border border-border bg-bg-subtle px-2.5 py-1.5 text-[12px]"
            >
              {profiles.length === 0 && <option value="">No saved FTP/FTPS connections</option>}
              {profiles.map((profile) => (
                <option key={profile.id} value={profile.id}>{profile.name}</option>
              ))}
            </select>
          </label>
          <button
            type="button"
            className="ghost-primary-button"
            onClick={() => void run()}
            disabled={!selected || running}
            aria-busy={running}
          >
            {running ? "Testing…" : "Run connection diagnostics"}
          </button>
          {error && <p role="alert" className="text-[11px] text-danger">{error}</p>}
          {report && (
            <div role="status" aria-live="polite" className="space-y-1 rounded-md border border-border bg-bg-subtle p-3 text-[12px]">
              {stages.map(([label, key]) => (
                <div key={key} className="flex items-center justify-between gap-3">
                  <span>{label}</span>
                  <span className={report[key] === "passed" ? "text-success" : report[key] === "failed" ? "text-danger" : "text-text-muted"}>
                    {report[key] === "notRun" ? "Not tested" : report[key] === "passed" ? "Passed" : "Failed"}
                  </span>
                </div>
              ))}
              <p className="pt-1 text-text-muted">
                DNS records: {report.resolvedIpv4 ? "IPv4 " : ""}{report.resolvedIpv6 ? "IPv6" : ""}
                {!report.resolvedIpv4 && !report.resolvedIpv6 ? "none" : ""}
                {report.connectedFamily ? ` · TCP: ${report.connectedFamily}` : ""}
              </p>
              <p className="pt-1 text-text">{report.advice}</p>
            </div>
          )}
        </div>
      )}
    </Card>
  );
}

function SecurityCard() {
  const [repairing, setRepairing] = useState(false);
  const [result, setResult] = useState<{
    checked: number;
    verified: number;
    missingRemoved: number;
    orphanedRetained: number;
  } | null>(null);

  const repair = async () => {
    if (repairing) return;
    setRepairing(true);
    setResult(null);
    try {
      const summary = await ipc.repairKeychainManifest();
      setResult(summary);
      toast.success("Credential inventory checked", "No saved secrets were deleted.");
    } catch (error) {
      toastError(error, "Credential inventory could not be checked");
    } finally {
      setRepairing(false);
    }
  };

  return (
    <Card icon={<ShieldCheck size={20} />} title="Security & Privacy"
      subtitle="Privacy and credential protections built into Ghost FTP.">
      <StatusRow label="No tracking"/>
      <StatusRow label="No analytics or telemetry"/>
      <StatusRow label="Credentials stored with the operating system keychain"/>
      <div className="mt-4 space-y-2">
        <p className="text-xs text-text-muted">
          Check credential inventory after a failed vault operation or system recovery.
          This reconciles only records confirmed absent; orphaned secrets remain protected
          for manual recovery. An unavailable or locked vault stops the operation.
        </p>
        <button type="button" className="ghost-mini-button"
          disabled={repairing} aria-busy={repairing}
          onClick={() => void repair()}>
          {repairing ? "Checking credential inventory…" : "Check and repair credential inventory"}
        </button>
        {result && (
          <div role="status" className="rounded-lg border border-border p-3 text-xs text-text-muted">
            <p>Checked: {result.checked} · Present: {result.verified}</p>
            <p>Missing records repaired: {result.missingRemoved}</p>
            <p>Existing secrets awaiting manual review: {result.orphanedRetained}</p>
          </div>
        )}
      </div>
    </Card>
  );
}

function StatusRow({ label }: { label: string }){return <div className="flex min-h-8 items-center gap-3 rounded-md border border-border-subtle bg-[#051929] px-3 text-[12px]"><span className="h-2 w-2 shrink-0 rounded-full bg-success"/><span>{label}</span></div>}

function AppearancePanel(){return <div className="mx-auto w-full max-w-4xl"><AppearanceCard/></div>}
function LanguagePanel({ locale, setLocale }: { locale: AppLocale; setLocale: (value: AppLocale) => void }){return <div className="mx-auto w-full max-w-4xl"><LanguageCard locale={locale} setLocale={setLocale}/></div>}
function TransfersPanel(){return <div className="mx-auto grid w-full max-w-5xl grid-cols-2 gap-4"><PerformanceCard/><TransfersCard/></div>}
function ConnectionPanel({ mutation, runMutation }: { mutation: SettingsAsyncMutation | null; runMutation: RunSettingsAsyncMutation }){return <div className="mx-auto w-full max-w-4xl space-y-4"><ConnectionCard mutation={mutation} runMutation={runMutation}/><NetworkDiagnosticsCard/></div>}
function RemoteAgentSecurityCard() {
  const [host, setHost] = useState<AgentHostStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [exposeNetwork, setExposeNetwork] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    void ipc.agentHostStatus()
      .then((status) => {
        if (live) {
          setHost(status);
          setExposeNetwork(status.bindAddress !== "127.0.0.1" && status.bindAddress !== "::1");
        }
      })
      .catch(() => { if (live) setError("Unable to read Remote Agent configuration"); });
    return () => { live = false; };
  }, []);
  const mutate = async (work: () => Promise<AgentHostStatus>) => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      setHost(await work());
    } catch (e) {
      setError(messageOf(e));
      toastError(e, "Remote Agent security action failed");
    } finally {
      setBusy(false);
    }
  };
  const setPermission = (publicKey: string, original: AgentPeerPermissions, key: keyof AgentPeerPermissions, value: boolean) => {
    void mutate(() => ipc.agentHostSetPeerPermissions(publicKey, { ...original, [key]: value }));
  };
  return (
    <Card icon={<ShieldCheck size={20}/>} title="Remote Agent · Device access"
      subtitle="Every controller has separate read, write, delete and terminal permissions.">
      {error && <p role="alert" className="mb-3 text-xs text-warning">{error}</p>}
      {!host ? <p className="text-xs text-text-muted">Loading Remote Agent permissions…</p> : (
        <div className="space-y-4 text-xs">
          <p className="text-text-muted">
            New paired devices start with read-only access. Writing, deletion and the terminal
            remain off until you approve them separately for each controller.
          </p>
          <label className="flex items-center justify-between gap-3">
            <span>Enable Remote Agent</span>
            <input type="checkbox" disabled={busy} checked={host.enabled}
              onChange={(event) => void mutate(() => ipc.agentHostSetEnabled(
                event.target.checked, host.port, exposeNetwork ? "0.0.0.0" : "127.0.0.1"
              ))}/>
          </label>
          <label className="flex items-start justify-between gap-3">
            <span>
              <strong className="block">Allow access from local network</strong>
              <span className="text-text-muted">Exposes the agent listener to other computers. Verify your OS firewall before enabling.</span>
            </span>
            <input type="checkbox" disabled={busy} checked={exposeNetwork}
              onChange={(event) => {
                const next = event.target.checked;
                setExposeNetwork(next);
                if (host.enabled) {
                  void mutate(() => ipc.agentHostSetEnabled(true, host.port, next ? "0.0.0.0" : "127.0.0.1"));
                }
              }}/>
          </label>
          {exposeNetwork && <p role="alert" className="rounded border border-warning/40 p-2 text-warning">
            Network exposure enabled. Other hosts can reach port {host.port}. Use Windows Firewall or Linux firewall rules to limit trusted networks.
          </p>}
          <div className="space-y-3">
            <strong className="block">Paired controllers ({host.peers.length})</strong>
            {host.peers.map((peer) => (
              <div key={peer.publicKey} className="rounded-lg border border-border p-3">
                <p className="font-semibold">{peer.name}</p>
                <p className="mt-1 break-all text-text-muted">Fingerprint: {peer.fingerprint}</p>
                <div className="mt-3 grid grid-cols-2 gap-2 sm:grid-cols-4">
                  {(["read", "write", "delete", "terminal"] as const).map((key) => (
                    <label key={key} className="flex items-center gap-2">
                      <input type="checkbox" disabled={busy} checked={peer.permissions[key]}
                        onChange={(event) => setPermission(peer.publicKey, peer.permissions, key, event.target.checked)}/>
                      <span className="capitalize">{key}</span>
                    </label>
                  ))}
                </div>
                <button type="button" disabled={busy} className="ghost-mini-button mt-3"
                  onClick={() => void mutate(() => ipc.agentHostRevokePeer(peer.publicKey))}>
                  Revoke device access
                </button>
              </div>
            ))}
            {!host.peers.length && <p className="text-text-muted">No paired remote controllers.</p>}
          </div>
          <p className="text-text-muted">
            Machine-wide emergency limits: terminal {host.allowExec ? "allowed" : "disabled"},
            file modifications {host.allowWrite ? "allowed" : "disabled"}. Device permissions cannot override these limits.
          </p>
          <div className="flex flex-wrap gap-3">
            <label className="flex items-center gap-2">
              <input type="checkbox" disabled={busy} checked={host.allowExec}
                onChange={(e) => void mutate(() => ipc.agentHostSetPolicy(e.target.checked, host.allowWrite))}/>
              Machine-wide terminal
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" disabled={busy} checked={host.allowWrite}
                onChange={(e) => void mutate(() => ipc.agentHostSetPolicy(host.allowExec, e.target.checked))}/>
              Machine-wide file modifications
            </label>
          </div>
        </div>
      )}
    </Card>
  );
}

function AgentBridgeSecurityCard() {
  const status = useBridge((state) => state.status);
  const loaded = useBridge((state) => state.loaded);
  const refresh = useBridge((state) => state.refresh);
  const start = useBridge((state) => state.start);
  const setEnabled = useBridge((state) => state.setEnabled);
  const setPolicy = useBridge((state) => state.setPolicy);
  const setSessionAccess = useBridge((state) => state.setSessionAccess);
  const revokeAllAccess = useBridge((state) => state.revokeAllAccess);
  const sessions = useConnections((state) => state.sessions);
  const profiles = useConnections((state) => state.profiles);
  const [busy, setBusy] = useState(false);
  const [confirmRevoke, setConfirmRevoke] = useState(false);

  useEffect(() => { void refresh(); }, [refresh]);

  const mutate = async (work: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try {
      await work();
    } catch (error) {
      // The store reports the backend error to the user. Keep the confirmation
      // visible, and never log a potentially sensitive backend error payload.
      console.warn("Agent Bridge settings action was not confirmed", typeof error);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card icon={<ShieldCheck size={20}/>} title="Agent Bridge · Local AI access"
      subtitle="Control local automation separately from the Remote Agent device service.">
      <p className="text-xs text-text-muted">
        This localhost endpoint can use authenticated remote sessions.
        Profile grants and auto-approval can survive restarts: review before enabling.
      </p>
      {!loaded && <p role="status" className="text-xs text-text-muted">Loading Agent Bridge controls…</p>}
      <ToggleRow label="Enable Agent Bridge (starts local listener)"
        checked={status.enabled} locked={!loaded || busy}
        onChange={(enabled) => void mutate(() => setEnabled(enabled))}/>
      <p role="status" className="text-xs text-text-muted">
        {status.running ? "Local Agent Bridge is listening." : "Local Agent Bridge is stopped."}
      </p>
      {status.enabled && !status.running && (
        <button type="button" className="ghost-mini-button" disabled={busy || !loaded}
          onClick={() => void mutate(start)}>Start local bridge now</button>
      )}
      <div className="space-y-2 border-t border-border pt-3">
        <p className="text-xs font-semibold">Approval policy</p>
        <ToggleRow label="Auto-approve every operation (high risk)"
          checked={status.policy.allowAll} locked={!loaded || busy}
          onChange={(allowAll) => void mutate(() => setPolicy({ ...status.policy, allowAll }))}/>
        <ToggleRow label="Auto-approve read-only operations"
          checked={status.policy.autoRead} locked={!loaded || busy}
          onChange={(autoRead) => void mutate(() => setPolicy({ ...status.policy, autoRead }))}/>
        <ToggleRow label="Auto-approve safe-looking SSH commands"
          checked={status.policy.autoSafeExec} locked={!loaded || busy}
          onChange={(autoSafeExec) => void mutate(() => setPolicy({ ...status.policy, autoSafeExec }))}/>
        <ToggleRow label="Allow sudo password reuse (high risk)"
          checked={status.policy.allowSudo} locked={!loaded || busy}
          onChange={(allowSudo) => void mutate(() => setPolicy({ ...status.policy, allowSudo }))}/>
      </div>
      <div className="space-y-2 border-t border-border pt-3">
        <p className="text-xs font-semibold">Connected session permissions</p>
        {sessions.length === 0 && <p className="text-xs text-text-muted">
          No connected sessions. Use Revoke all to remove stored grants for disconnected sites.
        </p>}
        {sessions.map((session) => (
          <ToggleRow key={session.sessionId}
            label={`Agent access: ${profiles.find((profile) => profile.id === session.profileId)?.name ?? session.sessionId}`}
            checked={status.enabledSessions.includes(session.sessionId)}
            locked={!loaded || busy || !status.enabled}
            onChange={(enabled) => void mutate(() => setSessionAccess(session.sessionId, enabled))}/>
        ))}
      </div>
      <div className="space-y-2 border-t border-border pt-3">
        <p className="text-xs text-text-muted">
          Revoke all stops listening, resets automatic approvals and removes persisted
          profile grants. It retains sites, passwords, saved commands and Skills.
        </p>
        {!confirmRevoke ? (
          <button type="button" className="ghost-mini-button" disabled={!loaded || busy}
            onClick={() => setConfirmRevoke(true)}>Revoke all Agent Bridge access…</button>
        ) : (
          <div className="flex flex-wrap gap-2">
            <button type="button" className="ghost-mini-button" disabled={busy}
              onClick={() => setConfirmRevoke(false)}>Cancel</button>
            <button type="button" className="ghost-mini-button" disabled={busy}
              onClick={() => void mutate(async () => {
                await revokeAllAccess();
                setConfirmRevoke(false);
              })}>Confirm revoke all access</button>
          </div>
        )}
      </div>
    </Card>
  );
}
function SecurityPanel(){return <div className="mx-auto w-full max-w-4xl space-y-4"><SecurityCard/><AgentBridgeSecurityCard/><RemoteAgentSecurityCard/></div>}
function ShortcutsCard(){return <Card icon={<Keyboard size={20}/>} title="Keyboard Shortcuts" subtitle="Core Ghost FTP shortcuts."><div className="grid grid-cols-[1fr_auto] gap-x-8 gap-y-2 text-[12px]"><span>New connection</span><kbd>Ctrl + N</kbd><span>Settings</span><kbd>Ctrl + ,</kbd><span>Open Transfers</span><kbd>Ctrl + T</kbd><span>Command palette</span><kbd>Ctrl + K</kbd></div></Card>}
function EditorRecoveryCard() {
  const [opening, setOpening] = useState(false);
  const gate = useRef(false);
  const open = async () => {
    if (gate.current) return;
    gate.current = true;
    setOpening(true);
    try {
      await ipc.editorOpenRecoveryFolder();
    } catch (error) {
      toastError(error, "Couldn't open editor recovery folder");
    } finally {
      gate.current = false;
      setOpening(false);
    }
  };
  return <Card icon={<ShieldCheck size={20}/>} title="Editor recovery" subtitle="Local copies are kept when remote edits cannot be confirmed.">
    <p className="text-xs text-text-muted">Review retained files before uploading them to a server. Closing an editor does not delete its recovery copy.</p>
    <button type="button" className="ghost-mini-button" disabled={opening} aria-busy={opening} onClick={() => void open()}>Open recovery folder</button>
  </Card>;
}
function AdvancedPanel(){return <div className="mx-auto grid w-full max-w-5xl gap-4 xl:grid-cols-2"><ShortcutsCard/><EditorRecoveryCard/><div className="xl:col-span-2"><TerminalCard/></div></div>}

function Nav({
  section,
  current,
  set,
  icon,
  label,
}: {
  section: Section;
  current: Section;
  set: (v: Section) => void;
  icon: React.ReactNode;
  label: string;
}) {
  const active = current === section;
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-current={active ? "page" : undefined}
      onClick={() => set(section)}
      className={`ghost-settings-tab flex shrink-0 items-center gap-2 rounded-md border px-3 py-2 text-left ${active ? "border-accent/45 bg-accent/15 text-white" : "border-transparent text-text-muted hover:bg-bg-hover hover:text-white"}`}
    >
      <span className="[&>svg]:h-[18px] [&>svg]:w-[18px]">{icon}</span>
      <span className="ghost-settings-tab-label">{label}</span>
    </button>
  );
}

function SelectRow({
  label,
  value,
  onChange,
  options,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  options: [string, string][];
}) {
  return (
    <label className="grid grid-cols-[150px_1fr] items-center gap-3 text-[12px]">
      <span className="text-text-muted">{label}</span>
      <span className="relative">
        <select
          className="w-full appearance-none rounded-md border border-border bg-[#051929] px-3 py-2 pr-8"
          value={value}
          onChange={(e) => onChange(e.target.value)}
        >
          {options.map(([optionValue, optionLabel]) => (
            <option key={optionValue} value={optionValue}>{optionLabel}</option>
          ))}
        </select>
        <ChevronDown size={13} className="pointer-events-none absolute right-2.5 top-2.5 text-text-dim"/>
      </span>
    </label>
  );
}

function AccentRow({
  value,
  onChange,
}: {
  value: string;
  onChange: (value: string) => void;
}) {
  const color = /^#[0-9a-f]{6}$/i.test(value) ? value : "#3b82f6";
  return (
    <div className="grid grid-cols-[150px_1fr] items-center gap-3 text-[12px]">
      <span className="text-text-muted">Accent Color</span>
      <div className="flex min-w-0 items-center gap-2">
        <input
          type="color"
          value={color}
          aria-label="Accent color"
          onChange={(event) => onChange(event.target.value)}
          className="h-8 w-12 cursor-pointer rounded border border-border bg-[#051929] p-1"
        />
        <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-text-dim">
          {value || "Theme default"}
        </span>
        <button
          type="button"
          className="ghost-mini-button"
          disabled={!value}
          onClick={() => onChange("")}
        >
          Reset
        </button>
      </div>
    </div>
  );
}

function ToggleRow({
  label,
  checked,
  onChange,
  locked = false,
}: {
  label: string;
  checked: boolean;
  onChange?: (v: boolean) => void;
  locked?: boolean;
}) {
  return (
    <div className="flex items-center justify-between gap-4 text-[12px]">
      <span className="text-text-muted">{label}</span>
      <button
        type="button"
        disabled={locked || !onChange}
        aria-label={label}
        aria-pressed={checked}
        aria-readonly={locked || !onChange ? true : undefined}
        onClick={() => onChange?.(!checked)}
        className={`relative h-5 w-9 rounded-full border ${checked ? "border-accent bg-accent-strong" : "border-border bg-[#041522]"}`}
      >
        <span className={`absolute top-[2px] h-3.5 w-3.5 rounded-full bg-white transition-all ${checked ? "left-[18px]" : "left-[2px]"}`}/>
      </button>
    </div>
  );
}

function RangeRow({
  label,
  value,
  min,
  max,
  onChange,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  onChange: (v: number) => void;
}) {
  return (
    <label className="grid grid-cols-[150px_1fr_28px] items-center gap-3 text-[12px]">
      <span className="text-text-muted">{label}</span>
      <input type="range" min={min} max={max} value={value} onChange={(e) => onChange(Number(e.target.value))}/>
      <strong>{value}</strong>
    </label>
  );
}

function NumberRow({
  label,
  value,
  onChange,
  min,
  max,
  fallback,
}: {
  label: string;
  value: number;
  onChange: (v: number) => void;
  min?: number;
  max?: number;
  fallback: number;
}) {
  return (
    <label className="grid grid-cols-[150px_1fr] items-center gap-3 text-[12px]">
      <span className="text-text-muted">{label}</span>
      <input
        className="rounded-md border border-border bg-[#051929] px-3 py-2"
        type="number"
        min={min}
        max={max}
        value={value}
        onChange={(e) => {
          const parsed = Number(e.target.value);
          onChange(Number.isFinite(parsed) ? parsed : fallback);
        }}
      />
    </label>
  );
}

function TextRow({
  label,
  value,
  placeholder,
  onChange,
}: {
  label: string;
  value: string;
  placeholder?: string;
  onChange: (v: string) => void;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);

  const commit = () => {
    if (draft !== value) onChange(draft);
  };

  return (
    <label className="grid grid-cols-[150px_1fr] items-center gap-3 text-[12px]">
      <span className="text-text-muted">{label}</span>
      <input
        className="min-w-0 rounded-md border border-border bg-[#051929] px-3 py-2"
        type="text"
        value={draft}
        placeholder={placeholder}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            commit();
            e.currentTarget.blur();
          } else if (e.key === "Escape") {
            setDraft(value);
            e.currentTarget.blur();
          }
        }}
      />
    </label>
  );
}

