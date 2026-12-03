import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { DiffPreview, DiffView } from "./DiffView";

interface BackupSnapshot {
  id: string;
  createdAt: string;
  originalPath: string;
  sha256: string;
  label: string | null;
  sizeBytes: number;
  permissions: number | null;
}

interface RestoreResult {
  path: string;
  snapshot: BackupSnapshot;
  safetyBackup: BackupSnapshot | null;
  permissionsRestored: boolean;
}

interface AppPaths {
  backupsDir: string;
}

interface BackupPanelProps {
  activePath: string | null;
  /** Whether the active editor tab has unsaved changes. */
  activeDirty: boolean;
  /** Current editor buffer for the active tab, used to preview unsaved changes. */
  activeContent: string | null;
  onRestored: (path: string) => void;
  onClose: () => void;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatCreatedAt(value: string): string {
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return value;
  return parsed.toLocaleString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function formatMode(mode: number | null): string {
  if (mode === null) return "—";
  return `0o${(mode & 0o7777).toString(8).padStart(3, "0")}`;
}

function parseIpcError(err: unknown): string {
  if (typeof err === "object" && err !== null && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

export function BackupPanel({
  activePath,
  activeDirty,
  activeContent,
  onRestored,
  onClose,
}: BackupPanelProps) {
  const [backups, setBackups] = useState<BackupSnapshot[]>([]);
  const [backupsDir, setBackupsDir] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [confirmId, setConfirmId] = useState<string | null>(null);
  const [restoringId, setRestoringId] = useState<string | null>(null);
  const [previewId, setPreviewId] = useState<string | null>(null);
  const [preview, setPreview] = useState<DiffPreview | null>(null);
  const [previewLoadingId, setPreviewLoadingId] = useState<string | null>(null);

  const loadBackups = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [list, paths] = await Promise.all([
        invoke<BackupSnapshot[]>("list_backups"),
        invoke<AppPaths>("get_app_paths"),
      ]);
      setBackups(list);
      setBackupsDir(paths.backupsDir);
    } catch (err) {
      setError(parseIpcError(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadBackups();
  }, [loadBackups]);

  const handlePreview = useCallback(
    async (snapshot: BackupSnapshot) => {
      if (previewId === snapshot.id) {
        setPreviewId(null);
        setPreview(null);
        return;
      }
      setPreviewLoadingId(snapshot.id);
      setError(null);
      try {
        const buffer =
          activeDirty && activePath === snapshot.originalPath
            ? activeContent
            : null;
        const result = await invoke<DiffPreview>("diff_with_backup", {
          snapshotId: snapshot.id,
          content: buffer,
        });
        setPreview(result);
        setPreviewId(snapshot.id);
      } catch (err) {
        setError(`Preview failed: ${parseIpcError(err)}`);
      } finally {
        setPreviewLoadingId(null);
      }
    },
    [previewId, activeDirty, activePath, activeContent],
  );

  const handleRestore = useCallback(
    async (snapshot: BackupSnapshot) => {
      setRestoringId(snapshot.id);
      setError(null);
      setStatus(null);
      try {
        const result = await invoke<RestoreResult>("restore_backup", {
          id: snapshot.id,
        });
        const safety = result.safetyBackup
          ? ` A safety backup of the previous contents was created (${result.safetyBackup.id}).`
          : "";
        const permissionNote = result.permissionsRestored
          ? ""
          : " Recorded permissions could not be applied.";
        setStatus(`Restored ${result.path}.${safety}${permissionNote}`);
        setConfirmId(null);
        setPreviewId(null);
        setPreview(null);
        await loadBackups();
        onRestored(result.path);
      } catch (err) {
        setError(`Restore failed: ${parseIpcError(err)}`);
      } finally {
        setRestoringId(null);
      }
    },
    [loadBackups, onRestored],
  );

  return (
    <section className="editor-area backup-area" aria-label="Configuration Backups">
      <div className="backup-header">
        <div className="backup-title">
          <strong>Configuration Backups</strong>
          <span className="backup-subtitle" title={backupsDir}>
            {backupsDir || "Resolving backup directory..."}
          </span>
        </div>
        <div className="backup-actions">
          <button
            type="button"
            className="mini-btn"
            onClick={() => void loadBackups()}
            disabled={loading}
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

      <div className="backup-list">
        {loading && backups.length === 0 ? (
          <div className="explorer-muted">Loading backups...</div>
        ) : backups.length === 0 ? (
          <div className="explorer-muted">
            No backups yet. A verified snapshot is created automatically before an
            existing file is overwritten.
          </div>
        ) : (
          backups.map((snapshot) => {
            const isActiveFile = activePath !== null && snapshot.originalPath === activePath;
            const isConfirming = confirmId === snapshot.id;
            const isRestoring = restoringId === snapshot.id;
            return (
              <article
                key={snapshot.id}
                className={`backup-item ${isActiveFile ? "active" : ""}`}
              >
                <div className="backup-item-main">
                  <span className="backup-path" title={snapshot.originalPath}>
                    {snapshot.originalPath}
                  </span>
                  <span className="backup-when">{formatCreatedAt(snapshot.createdAt)}</span>
                </div>
                <div className="backup-item-meta">
                  <span>{snapshot.label ?? "snapshot"}</span>
                  <span>{formatBytes(snapshot.sizeBytes)}</span>
                  <span>{formatMode(snapshot.permissions)}</span>
                  <span className="backup-hash" title={snapshot.sha256}>
                    sha256 {snapshot.sha256.slice(0, 12)}
                  </span>
                  <span className="backup-id">{snapshot.id}</span>
                </div>
                {isConfirming ? (
                  <div className="backup-confirm" role="alert">
                    <span>
                      Overwrite <strong>{snapshot.originalPath}</strong> with this
                      snapshot? The current file is backed up first.
                    </span>
                    <div className="permission-prompt-actions">
                      <button
                        type="button"
                        className="mini-btn danger-btn"
                        disabled={isRestoring}
                        onClick={() => void handleRestore(snapshot)}
                      >
                        {isRestoring ? "Restoring..." : "Confirm restore"}
                      </button>
                      <button
                        type="button"
                        className="mini-btn"
                        disabled={isRestoring}
                        onClick={() => setConfirmId(null)}
                      >
                        Cancel
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="backup-item-actions">
                    <button
                      type="button"
                      className="mini-btn"
                      disabled={previewLoadingId !== null}
                      onClick={() => void handlePreview(snapshot)}
                      title="Preview this snapshot against the current contents"
                    >
                      {previewLoadingId === snapshot.id
                        ? "Comparing..."
                        : previewId === snapshot.id
                          ? "Hide preview"
                          : "Preview"}
                    </button>
                    <button
                      type="button"
                      className="mini-btn"
                      disabled={restoringId !== null}
                      onClick={() => {
                        setStatus(null);
                        setError(null);
                        setConfirmId(snapshot.id);
                      }}
                    >
                      Restore
                    </button>
                  </div>
                )}
                {previewId === snapshot.id && preview && (
                  <DiffView preview={preview} />
                )}
              </article>
            );
          })
        )}
      </div>
    </section>
  );
}
