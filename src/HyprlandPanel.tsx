import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type HyprlandConfigFormat = "classic" | "lua";

interface HyprlandConfigFile {
  path: string;
  format: HyprlandConfigFormat;
  sourcedFrom: string | null;
  line: number | null;
  depth: number;
  bytes: number;
  readable: boolean;
  problem: string | null;
}

interface HyprlandMissingSource {
  raw: string;
  includedFrom: string;
  line: number;
  reason: string;
}

interface ConfigRoot {
  id: string;
  label: string;
  path: string;
  readOnly: boolean;
}

interface HyprlandConfigTree {
  roots: ConfigRoot[];
  mainConfig: string | null;
  format: HyprlandConfigFormat | null;
  files: HyprlandConfigFile[];
  missingSources: HyprlandMissingSource[];
  warnings: string[];
}

interface HyprlandEntry {
  section: "keybindings" | "monitors" | "animations" | "windowRules";
  file: string;
  line: number;
  text: string;
}

interface HyprlandSummary {
  keybindings: HyprlandEntry[];
  monitors: HyprlandEntry[];
  animations: HyprlandEntry[];
  windowRules: HyprlandEntry[];
  scannedFiles: number;
  notes: string[];
}

interface HyprlandDetection {
  installed: boolean;
  running: boolean;
  version: string | null;
  instanceSignature: string | null;
  sessionDesktop: string | null;
  sessionType: string | null;
  notes: string[];
}

interface HyprlandStatus {
  detection: HyprlandDetection;
  config: HyprlandConfigTree;
  summary: HyprlandSummary;
}

interface HyprlandPanelProps {
  inTauri: boolean;
  onClose: () => void;
}

function parseIpcError(err: unknown): string {
  if (typeof err === "object" && err !== null && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function fileName(path: string): string {
  const parts = path.split("/");
  return parts[parts.length - 1] || path;
}

function formatLabel(format: HyprlandConfigFormat | null): string {
  if (format === "lua") return "Lua config";
  if (format === "classic") return "hyprlang config";
  return "unknown format";
}

function SectionCard({
  title,
  entries,
  emptyLabel,
}: {
  title: string;
  entries: HyprlandEntry[];
  emptyLabel: string;
}) {
  return (
    <article className="hyprland-card section-card">
      <div className="hyprland-card-head">
        <strong>{title}</strong>
        <span className="section-count">{entries.length}</span>
      </div>
      {entries.length === 0 ? (
        <div className="hyprland-note">{emptyLabel}</div>
      ) : (
        <ul className="entry-list">
          {entries.map((entry) => (
            <li key={`${entry.file}:${entry.line}`} className="entry-row">
              <span
                className="entry-location"
                title={`${entry.file}:${entry.line}`}
              >
                {fileName(entry.file)}:{entry.line}
              </span>
              <code className="entry-text">{entry.text}</code>
            </li>
          ))}
        </ul>
      )}
    </article>
  );
}

export function HyprlandPanel({ inTauri, onClose }: HyprlandPanelProps) {
  const [status, setStatus] = useState<HyprlandStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    if (!inTauri) {
      setLoading(false);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      setStatus(await invoke<HyprlandStatus>("get_hyprland_status"));
    } catch (err) {
      setError(`Could not inspect Hyprland: ${parseIpcError(err)}`);
    } finally {
      setLoading(false);
    }
  }, [inTauri]);

  useEffect(() => {
    void load();
  }, [load]);

  const detection = status?.detection;
  const config = status?.config;
  const summary = status?.summary;

  return (
    <section className="editor-area hyprland-area" aria-label="Hyprland Configuration">
      <div className="hyprland-header">
        <div className="hyprland-title">
          <strong>Hyprland</strong>
          <span className="hyprland-subtitle">
            Read-only inspection. SysDeck never reloads Hyprland or applies
            configuration changes.
          </span>
        </div>
        <div className="hyprland-actions">
          <button
            type="button"
            className="mini-btn"
            disabled={loading}
            onClick={() => void load()}
          >
            {loading ? "Refreshing..." : "Refresh"}
          </button>
          <button type="button" className="mini-btn" onClick={onClose}>
            Back to editor
          </button>
        </div>
      </div>

      {error && (
        <div className="error-bar" role="alert">
          <span>{error}</span>
          <button
            type="button"
            className="notice-dismiss"
            onClick={() => setError(null)}
            aria-label="Dismiss error"
          >
            ×
          </button>
        </div>
      )}

      {!inTauri && (
        <div className="explorer-muted">
          Launch via Tauri to detect Hyprland and inspect its configuration.
        </div>
      )}

      {loading && !status ? (
        <div className="explorer-muted hyprland-body">
          Inspecting Hyprland...
        </div>
      ) : status && detection && config && summary ? (
        <div className="hyprland-body">
          <article className="hyprland-card">
            <div className="hyprland-card-head">
              <strong>Detection</strong>
              <div className="detect-badges">
                <span
                  className={`status-badge ${detection.installed ? "ok" : "off"}`}
                >
                  {detection.installed ? "installed" : "not installed"}
                </span>
                <span
                  className={`status-badge ${detection.running ? "ok" : "off"}`}
                >
                  {detection.running ? "running" : "not running"}
                </span>
              </div>
            </div>

            <dl className="detect-grid">
              <div className="detect-item">
                <dt className="detect-label">Version</dt>
                <dd className="detect-value">{detection.version ?? "—"}</dd>
              </div>
              <div className="detect-item">
                <dt className="detect-label">Session</dt>
                <dd className="detect-value">
                  {[detection.sessionDesktop, detection.sessionType]
                    .filter(Boolean)
                    .join(" • ") || "—"}
                </dd>
              </div>
              <div className="detect-item">
                <dt className="detect-label">Instance signature</dt>
                <dd className="detect-value" title={detection.instanceSignature ?? undefined}>
                  {detection.instanceSignature ?? "—"}
                </dd>
              </div>
              <div className="detect-item">
                <dt className="detect-label">Config format</dt>
                <dd className="detect-value">{formatLabel(config.format)}</dd>
              </div>
            </dl>

            {detection.notes.map((note) => (
              <div className="hyprland-warning" key={note}>
                {note}
              </div>
            ))}
          </article>

          <article className="hyprland-card">
            <div className="hyprland-card-head">
              <strong>Configuration files</strong>
              <span className="hyprland-note">
                {config.files.length} file
                {config.files.length === 1 ? "" : "s"} ·{" "}
                {summary.scannedFiles} scanned
              </span>
            </div>

            {config.mainConfig && (
              <div className="hyprland-main-config">
                <span className="detect-label">Main config</span>
                <code title={config.mainConfig}>{config.mainConfig}</code>
              </div>
            )}

            <div className="config-roots">
              {config.roots.map((root) => (
                <span className="config-root" key={root.id} title={root.path}>
                  {root.label}
                  {root.readOnly ? " (read-only)" : ""}
                </span>
              ))}
            </div>

            {config.files.length === 0 ? (
              <div className="explorer-muted">
                No Hyprland config file was found.
              </div>
            ) : (
              <ul className="config-file-list">
                {config.files.map((file) => (
                  <li
                    key={file.path}
                    className={`config-file ${file.sourcedFrom ? "sourced" : ""}`}
                    style={{ paddingLeft: 10 + file.depth * 16 }}
                  >
                    <div className="config-file-main">
                      <span className="config-file-name">
                        {fileName(file.path)}
                      </span>
                      <span className="config-file-format">
                        {file.format === "lua" ? "lua" : "conf"}
                      </span>
                      {file.depth === 0 && (
                        <span className="config-file-main-tag">main</span>
                      )}
                      {!file.readable && (
                        <span className="config-file-bad">unreadable</span>
                      )}
                      <span className="config-file-size">
                        {formatBytes(file.bytes)}
                      </span>
                    </div>
                    <div className="config-file-meta" title={file.path}>
                      {file.sourcedFrom && file.line
                        ? `included by ${fileName(file.sourcedFrom)}:${file.line}`
                        : file.path}
                    </div>
                    {file.problem && (
                      <div className="hyprland-warning">{file.problem}</div>
                    )}
                  </li>
                ))}
              </ul>
            )}

            {config.missingSources.length > 0 && (
              <div className="config-problems">
                <strong>Unresolved includes</strong>
                <ul>
                  {config.missingSources.map((missing) => (
                    <li key={`${missing.includedFrom}:${missing.line}:${missing.raw}`}>
                      <code>{missing.raw}</code> at{" "}
                      {fileName(missing.includedFrom)}:{missing.line} —{" "}
                      {missing.reason}
                    </li>
                  ))}
                </ul>
              </div>
            )}

            {config.warnings.map((warning) => (
              <div className="hyprland-warning" key={warning}>
                {warning}
              </div>
            ))}
          </article>

          <div className="section-grid">
            <SectionCard
              title="Keybindings"
              entries={summary.keybindings}
              emptyLabel="No keybindings found in the config files."
            />
            <SectionCard
              title="Monitors"
              entries={summary.monitors}
              emptyLabel="No monitor rules found."
            />
            <SectionCard
              title="Animations"
              entries={summary.animations}
              emptyLabel="No animation settings found."
            />
            <SectionCard
              title="Window rules"
              entries={summary.windowRules}
              emptyLabel="No window or layer rules found."
            />
          </div>

          {summary.notes.map((note) => (
            <div className="hyprland-warning" key={note}>
              {note}
            </div>
          ))}

          <p className="hyprland-disclaimer">
            Detection and section recognition are read-only. A valid-looking
            config has not been applied or reloaded; use your own terminal to run{" "}
            <code>hyprctl reload</code> after reviewing the files.
          </p>
        </div>
      ) : (
        <div className="explorer-muted hyprland-body">
          No Hyprland status was returned.
        </div>
      )}
    </section>
  );
}
