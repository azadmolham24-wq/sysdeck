import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type NixConfigLayout = "traditional" | "flake" | "mixed";

interface NixConfigEntry {
  fileName: string;
  path: string;
}

interface NixConfigRoot {
  root: {
    id: string;
    label: string;
    path: string;
    readOnly: boolean;
  };
  layout: NixConfigLayout;
  entryPoints: NixConfigEntry[];
}

interface GenerationInfo {
  id: number;
  label: string;
  current: boolean;
}

interface CommandPreview {
  command: string;
  args: string[];
  requiresElevation: boolean;
  description: string;
  workingDir: string | null;
}

type SystemOperation =
  | { kind: "switch"; target: string }
  | { kind: "rollback" };

interface PendingOperation {
  id: string;
  operation: SystemOperation;
  preview: CommandPreview;
}

interface CommandOutput {
  program: string;
  args: string[];
  statusCode: number | null;
  stdout: string;
  stderr: string;
}

interface OperationRun {
  preview: CommandPreview;
  output: CommandOutput;
  elevationDenied: boolean;
}

interface NixosPanelProps {
  inTauri: boolean;
  onClose: () => void;
}

const LAYOUT_LABELS: Record<NixConfigLayout, string> = {
  traditional: "traditional",
  flake: "flake",
  mixed: "flake + traditional",
};

function formatCommand(command: string, args: string[]): string {
  return [command, ...args].join(" ");
}

function formatStatus(output: CommandOutput): string {
  return output.statusCode === null
    ? "terminated by a signal"
    : `exit code ${output.statusCode}`;
}

function parseIpcError(err: unknown): string {
  if (typeof err === "object" && err !== null && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

/** Configuration roots that `nixos-rebuild` may be pointed at. */
function switchableRoots(roots: NixConfigRoot[]): NixConfigRoot[] {
  return roots.filter((entry) => entry.root.id !== "home-manager");
}

export function NixosPanel({ inTauri, onClose }: NixosPanelProps) {
  const [roots, setRoots] = useState<NixConfigRoot[]>([]);
  const [generations, setGenerations] = useState<GenerationInfo[]>([]);
  const [target, setTarget] = useState<string>("");
  const [loading, setLoading] = useState(true);
  const [preparing, setPreparing] = useState(false);
  const [running, setRunning] = useState(false);
  const [dialog, setDialog] = useState<PendingOperation | null>(null);
  const [run, setRun] = useState<OperationRun | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);

  const candidates = useMemo(() => switchableRoots(roots), [roots]);

  const loadGenerations = useCallback(async () => {
    try {
      const list = await invoke<GenerationInfo[]>("list_nixos_generations");
      setGenerations(list);
    } catch (err) {
      setError(`Could not list generations: ${parseIpcError(err)}`);
    }
  }, []);

  const load = useCallback(async () => {
    if (!inTauri) {
      setLoading(false);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const discovered = await invoke<NixConfigRoot[]>("list_nixos_configs");
      setRoots(discovered);
      const first = switchableRoots(discovered)[0];
      setTarget((current) =>
        current && discovered.some((entry) => entry.root.path === current)
          ? current
          : (first?.root.path ?? ""),
      );
    } catch (err) {
      setError(`Could not list NixOS configurations: ${parseIpcError(err)}`);
    } finally {
      setLoading(false);
    }
    await loadGenerations();
  }, [inTauri, loadGenerations]);

  useEffect(() => {
    void load();
  }, [load]);

  /** Asks the backend for the exact command; this never runs it. */
  const handlePrepare = useCallback(async (operation: SystemOperation) => {
    setPreparing(true);
    setError(null);
    setStatus(null);
    try {
      const pending = await invoke<PendingOperation>("prepare_nixos_operation", {
        operation,
      });
      setDialog(pending);
    } catch (err) {
      setError(parseIpcError(err));
    } finally {
      setPreparing(false);
    }
  }, []);

  /** Runs the command shown in the dialog, only after explicit confirmation. */
  const handleConfirm = useCallback(async () => {
    if (!dialog) return;
    const pending = dialog;
    setRunning(true);
    setError(null);
    setStatus(null);
    try {
      const result = await invoke<OperationRun>("confirm_nixos_operation", {
        pendingId: pending.id,
      });
      setRun(result);
      setDialog(null);
      if (result.output.statusCode === 0) {
        setStatus("The system command finished with exit code 0.");
      } else {
        setStatus(null);
      }
      await loadGenerations();
    } catch (err) {
      setDialog(null);
      setError(parseIpcError(err));
    } finally {
      setRunning(false);
    }
  }, [dialog, loadGenerations]);

  const selectedRoot = candidates.find(
    (entry) => entry.root.path === target,
  );

  return (
    <section className="editor-area nixos-area" aria-label="NixOS System">
      <div className="nixos-header">
        <div className="nixos-title">
          <strong>NixOS System</strong>
          <span className="nixos-subtitle">
            Generations are read-only. Switch and rollback run only after you
            confirm the exact command.
          </span>
        </div>
        <div className="nixos-actions">
          <button
            type="button"
            className="mini-btn"
            disabled={loading || running}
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

      {status && (
        <div className="notice-bar" role="status">
          <span>{status}</span>
          <button
            type="button"
            className="notice-dismiss"
            onClick={() => setStatus(null)}
            aria-label="Dismiss message"
          >
            ×
          </button>
        </div>
      )}

      {!inTauri && (
        <div className="explorer-muted">
          Launch via Tauri to inspect generations and run system operations.
        </div>
      )}

      <div className="nixos-body">
        <article className="nixos-section">
          <div className="nixos-section-head">
            <strong>System generations</strong>
            <span className="nixos-note">
              <code>nixos-rebuild list-generations --json</code> (read-only)
            </span>
          </div>
          {loading && generations.length === 0 ? (
            <div className="explorer-muted">Loading generations...</div>
          ) : generations.length === 0 ? (
            <div className="explorer-muted">
              No system generations found on this host.
            </div>
          ) : (
            <ul className="generation-list">
              {generations.map((generation) => (
                <li
                  key={generation.id}
                  className={`generation-row ${generation.current ? "current" : ""}`}
                >
                  <span className="generation-id">#{generation.id}</span>
                  <span className="generation-label">
                    {generation.label || "no timestamp reported"}
                  </span>
                  {generation.current && (
                    <span className="generation-current">current</span>
                  )}
                </li>
              ))}
            </ul>
          )}
        </article>

        <article className="nixos-section">
          <div className="nixos-section-head">
            <strong>Controlled system operations</strong>
            <span className="nixos-note">
              Nothing runs until you confirm; elevation uses your normal
              <code> sudo </code> visibly.
            </span>
          </div>

          {candidates.length === 0 ? (
            <div className="explorer-muted">
              No NixOS configuration root was discovered, so there is nothing to
              switch to. Home Manager configurations are not installed with
              <code> nixos-rebuild</code>.
            </div>
          ) : (
            <>
              <label className="nixos-target">
                <span>Configuration to activate</span>
                <select
                  value={target}
                  disabled={preparing || running}
                  onChange={(e) => setTarget(e.target.value)}
                >
                  {candidates.map((entry) => (
                    <option key={entry.root.id} value={entry.root.path}>
                      {entry.root.label} — {entry.root.path} (
                      {LAYOUT_LABELS[entry.layout]})
                    </option>
                  ))}
                </select>
              </label>

              <div className="nixos-operation-actions">
                <button
                  type="button"
                  className="mini-btn"
                  disabled={!target || preparing || running}
                  onClick={() =>
                    void handlePrepare({ kind: "switch", target })
                  }
                >
                  {preparing ? "Preparing..." : "Switch to this configuration..."}
                </button>
                <button
                  type="button"
                  className="mini-btn"
                  disabled={preparing || running}
                  onClick={() => void handlePrepare({ kind: "rollback" })}
                >
                  Roll back to previous generation...
                </button>
              </div>
              {selectedRoot && selectedRoot.root.readOnly && (
                <div className="nixos-note">
                  {selectedRoot.root.path} is root-owned; the switch writes the
                  new generation and boot entry as root.
                </div>
              )}
            </>
          )}
        </article>

        {run && (
          <article className="nixos-section">
            <div className="nixos-section-head">
              <strong>Last command output</strong>
              <span className="nixos-note">{formatStatus(run.output)}</span>
            </div>
            <code className="op-command">
              {formatCommand(run.preview.command, run.preview.args)}
            </code>
            {run.preview.workingDir && (
              <div className="nixos-note">
                Working directory: <code>{run.preview.workingDir}</code>
              </div>
            )}
            {run.elevationDenied && (
              <div className="op-warning" role="alert">
                sudo could not authenticate without a password, so nothing was
                activated. Run <code>sudo -v</code> in the terminal panel (or
                your own terminal) to authenticate visibly, then confirm the
                operation again. SysDeck never asks for or handles your password.
              </div>
            )}
            <div className="op-output">
              <div className="op-output-meta">
                <span>stdout</span>
                <span>{run.output.stdout.length} bytes</span>
              </div>
              <pre>{run.output.stdout || "(no stdout)"}</pre>
              <div className="op-output-meta">
                <span>stderr</span>
                <span>{run.output.stderr.length} bytes</span>
              </div>
              <pre>{run.output.stderr || "(no stderr)"}</pre>
            </div>
          </article>
        )}
      </div>

      {dialog && (
        <div
          className="op-dialog-backdrop"
          role="presentation"
          onClick={() => {
            if (!running) {
              setDialog(null);
              setStatus("Operation cancelled; nothing was run.");
            }
          }}
        >
          <div
            className="op-dialog"
            role="dialog"
            aria-modal="true"
            aria-labelledby="op-dialog-title"
            onClick={(e) => e.stopPropagation()}
          >
            <h2 id="op-dialog-title">
              {dialog.operation.kind === "rollback"
                ? "Confirm system rollback"
                : "Confirm system switch"}
            </h2>

            <div className="op-dialog-block">
              <span className="op-dialog-label">What this will do</span>
              <p>{dialog.preview.description}</p>
            </div>

            <div className="op-dialog-block">
              <span className="op-dialog-label">Exact command</span>
              <code className="op-command">
                {formatCommand(dialog.preview.command, dialog.preview.args)}
              </code>
              {dialog.preview.workingDir && (
                <span className="nixos-note">
                  Working directory: <code>{dialog.preview.workingDir}</code>
                </span>
              )}
            </div>

            {dialog.preview.requiresElevation && (
              <div className="op-warning">
                This runs through <code>sudo -n</code>, your normal elevation
                mechanism, shown above. sudo never prompts inside SysDeck: if
                credentials are not cached the command fails and the full error
                is shown. Authenticate first with <code>sudo -v</code> in the
                terminal panel.
              </div>
            )}

            <div className="op-dialog-actions">
              <button
                type="button"
                className="mini-btn"
                disabled={running}
                onClick={() => {
                  setDialog(null);
                  setStatus("Operation cancelled; nothing was run.");
                }}
              >
                Cancel
              </button>
              <button
                type="button"
                className="mini-btn danger-btn"
                disabled={running}
                onClick={() => void handleConfirm()}
              >
                {running ? "Running..." : "Confirm and run"}
              </button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}
