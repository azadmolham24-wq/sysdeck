import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { DiffPreview, DiffView } from "./DiffView";
import { ConceptHelp, DangerNotice, ErrorNotice, ScopeBadge } from "./Explain";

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

interface PanelError {
  code: string | null;
  message: string;
  context?: string;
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
  const [error, setError] = useState<PanelError | null>(null);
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
      setError({
        ...parseIpcError(err),
        context: "No backups could be listed. No files were changed.",
      });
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
        setError({
          ...parseIpcError(err),
          context:
            "The comparison could not be built. Nothing was restored or changed on disk.",
        });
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
          ? ` The file that was there before this restore is saved as safety backup ${result.safetyBackup.id}.`
          : " No safety backup of the previous contents was reported, so this overwrite may not be reversible.";
        const permissionNote = result.permissionsRestored
          ? ""
          : " The recorded file permissions could not be applied, so other users may not be able to read or change the file as before.";
        setStatus(
          `Restored ${result.path}. The file on disk now matches this snapshot.${safety}${permissionNote}`,
        );
        setConfirmId(null);
        setPreviewId(null);
        setPreview(null);
        await loadBackups();
        onRestored(result.path);
      } catch (err) {
        setError({
          ...parseIpcError(err),
          context:
            "Nothing was restored by this attempt. Check the real message below before retrying.",
        });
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
          <div className="section-title-group">
            <strong>Configuration Backups</strong>
            <ConceptHelp concept="backup-snapshot" />
          </div>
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
        <ErrorNotice
          code={error.code}
          message={error.message}
          context={error.context}
          onDismiss={() => setError(null)}
        />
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
            existing file is overwritten. Viewing and comparing backups never
            changes a file.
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
                    <div className="section-title-group">
                      <strong>Replace the file on disk?</strong>
                      <ScopeBadge scope="file" />
                    </div>
                    <DangerNotice title="This overwrites the current file">
                      <p>
                        <strong>{snapshot.originalPath}</strong> will be
                        replaced with this snapshot's contents. This is an
                        ordinary file edit: it does not reload, apply, or switch
                        anything, and the running system keeps using the old
                        settings until it reads the file again.
                      </p>
                      <p>
                        A safety backup of the current contents is made first,
                        so you can undo this by restoring that newer backup. If
                        the safety backup cannot be created, the restore is
                        refused.
                      </p>
                      <p>
                        Only the file contents are restored. Ownership and other
                        metadata are not changed; permissions are restored when
                        SysDeck can do so and reported otherwise.
                      </p>
                    </DangerNotice>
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
                  <>
                    <p className="plain-line muted-line">
                      Preview only: this compares the snapshot with the current
                      file and never restores or changes anything.
                    </p>
                    <DiffView preview={preview} />
                  </>
                )}
              </article>
            );
          })
        )}
      </div>
    </section>
  );
}
