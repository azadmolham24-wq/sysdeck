import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AdvancedDetails, ConceptHelp, ErrorNotice, ScopeBadge } from "./Explain";
import { CHANGE_SCOPES, SECTION_CONCEPTS } from "./explanations";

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

interface PanelError {
  code: string | null;
  message: string;
}

function parseIpcError(err: unknown): PanelError {
  if (typeof err === "object" && err !== null) {
    const obj = err as { code?: unknown; message?: unknown };
    return {
      code: typeof obj.code === "string" ? obj.code : null,
      message: "message" in obj ? String(obj.message) : String(err),
    };
  }
  return { code: null, message: String(err) };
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
  section,
  entries,
  emptyLabel,
}: {
  title: string;
  section: "keybindings" | "monitors" | "animations" | "windowRules";
  entries: HyprlandEntry[];
  emptyLabel: string;
}) {
  return (
    <article className="hyprland-card section-card">
      <div className="hyprland-card-head">
        <div className="section-title-group">
          <strong>{title}</strong>
          <ConceptHelp concept={SECTION_CONCEPTS[section]} />
        </div>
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
  const [error, setError] = useState<PanelError | null>(null);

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
      setError(parseIpcError(err));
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
            Inspect how your window manager is set up. This screen only reads
            files: it never reloads Hyprland and never applies changes.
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
        <ErrorNotice
          code={error.code}
          message={error.message}
          context="No files were changed."
          onDismiss={() => setError(null)}
        />
      )}

      {!inTauri && (
        <div className="explorer-muted">
          Launch SysDeck as a desktop app to detect Hyprland and inspect its
          configuration.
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
              <div className="section-title-group">
                <strong>Detection</strong>
                <ConceptHelp concept="hyprland" label="What is Hyprland?" />
              </div>
              <div className="detect-badges">
                <span
                  className={`status-badge ${detection.installed ? "ok" : "off"}`}
                  title={
                    detection.installed
                      ? "The Hyprland software is present on this computer."
                      : "The Hyprland software was not found on this computer."
                  }
                >
                  {detection.installed ? "installed" : "not installed"}
                </span>
                <span
                  className={`status-badge ${detection.running ? "ok" : "off"}`}
                  title={
                    detection.running
                      ? "A Hyprland session is running and answered a status request."
                      : "No running Hyprland session answered, so live state is unavailable."
                  }
                >
                  {detection.running ? "running" : "not running"}
                </span>
              </div>
            </div>

            <p className="plain-line">
              {detection.running
                ? "Hyprland is installed and this session is running it, so the values below describe what is actually in use now."
                : detection.installed
                  ? "Hyprland is installed but not running in this session. The config files can still be read and tested; anything that needs a live session is unavailable."
                  : "Hyprland was not found on this computer. Your config files can still be read and tested if they exist, but nothing can be checked against a running session."}
            </p>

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
                <dt className="detect-label">
                  Instance signature{" "}
                  <ConceptHelp concept="instance-signature" label="?" />
                </dt>
                <dd className="detect-value" title={detection.instanceSignature ?? undefined}>
                  {detection.instanceSignature ?? "—"}
                </dd>
              </div>
              <div className="detect-item">
                <dt className="detect-label">Config format</dt>
                <dd className="detect-value">
                  {formatLabel(config.format)}{" "}
                  <ConceptHelp
                    concept={config.format === "lua" ? "lua-config" : "hyprlang"}
                    label="?"
                  />
                </dd>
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
              <div className="section-title-group">
                <strong>Configuration files</strong>
                <ConceptHelp concept="config-file" />
              </div>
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

            <p className="plain-line">
              Hyprland reads the main config, then every file that config pulls
              in. All of them are listed here because changing an included file
              affects Hyprland just as much as changing the main one.
            </p>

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
                No Hyprland config file was found. Hyprland may be using its
                built-in defaults, or the config may live somewhere SysDeck does
                not search ({config.roots.map((root) => root.path).join(", ") ||
                  "no locations found"}
                ).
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
                      {file.sourcedFrom && <span className="config-file-main-tag">included</span>}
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
                      <div className="hyprland-warning">
                        This file exists but could not be read: {file.problem}.
                        Its settings are not included in the summary below.
                      </div>
                    )}
                  </li>
                ))}
              </ul>
            )}

            {config.missingSources.length > 0 && (
              <div className="config-problems">
                <strong>Included files that could not be found</strong>
                <p className="plain-line">
                  A config file asks for these files, but they are not at the
                  expected location. Hyprland will skip them, so any settings
                  they were supposed to provide are missing.
                </p>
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
              section="keybindings"
              entries={summary.keybindings}
              emptyLabel="No keybindings found in the config files."
            />
            <SectionCard
              title="Monitors"
              section="monitors"
              entries={summary.monitors}
              emptyLabel="No monitor rules found."
            />
            <SectionCard
              title="Animations"
              section="animations"
              entries={summary.animations}
              emptyLabel="No animation settings found."
            />
            <SectionCard
              title="Window rules"
              section="windowRules"
              entries={summary.windowRules}
              emptyLabel="No window or layer rules found."
            />
          </div>

          {summary.notes.map((note) => (
            <div className="hyprland-warning" key={note}>
              {note}
            </div>
          ))}

          <article className="hyprland-card">
            <div className="hyprland-card-head">
              <div className="section-title-group">
                <strong>Editing these files</strong>
                <ScopeBadge scope="file" />
                <ConceptHelp concept="reload" label="When do changes take effect?" />
              </div>
            </div>
            <p className="plain-line">{CHANGE_SCOPES.file.plain}</p>
            <p className="plain-line">
              To apply edits, you reload Hyprland yourself. SysDeck will not run
              this for you. The exact command is:
            </p>
            <AdvancedDetails summary="Show the reload command">
              <code className="op-command">hyprctl reload</code>
            </AdvancedDetails>
            <p className="plain-line">
              One thing to know: detected problems are about the text of the
              config, not about whether Hyprland accepted it. A config can pass
              every check and still fail to load.
            </p>
          </article>
        </div>
      ) : (
        <div className="explorer-muted hyprland-body">
          No Hyprland status was returned. Nothing was changed.
        </div>
      )}
    </section>
  );
}
