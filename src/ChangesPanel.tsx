import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { DiffPreview, DiffView } from "./DiffView";

export interface ChangesTab {
  id: string;
  path: string | null;
  name: string;
  content: string;
  savedContent: string;
}

interface ChangesPanelProps {
  openTabs: ChangesTab[];
  activeTabId: string | null;
  inTauri: boolean;
  onSelectTab: (tabId: string) => void;
  onClose: () => void;
}

function isUnsaved(tab: ChangesTab): boolean {
  return tab.path === null
    ? tab.content.length > 0
    : tab.content !== tab.savedContent;
}

function parseIpcError(err: unknown): string {
  if (typeof err === "object" && err !== null && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

/**
 * Cross-file change review. Every diff is computed read-only on demand; there is
 * no action here that saves, applies, or reverts anything.
 */
export function ChangesPanel({
  openTabs,
  activeTabId,
  inTauri,
  onSelectTab,
  onClose,
}: ChangesPanelProps) {
  const [previews, setPreviews] = useState<Record<string, DiffPreview>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [selectedId, setSelectedId] = useState<string | null>(activeTabId);

  const unsavedTabs = useMemo(() => openTabs.filter(isUnsaved), [openTabs]);
  const cleanTabs = useMemo(() => openTabs.filter((t) => !isUnsaved(t)), [openTabs]);

  const loadDiffs = useCallback(async () => {
    if (!inTauri) return;
    const targets = openTabs.filter(
      (tab): tab is ChangesTab & { path: string } =>
        tab.path !== null && isUnsaved(tab),
    );
    if (targets.length === 0) {
      setPreviews({});
      setErrors({});
      return;
    }

    setLoading(true);
    const nextPreviews: Record<string, DiffPreview> = {};
    const nextErrors: Record<string, string> = {};
    await Promise.all(
      targets.map(async (tab) => {
        try {
          nextPreviews[tab.id] = await invoke<DiffPreview>(
            "diff_editor_buffer",
            { path: tab.path, content: tab.content },
          );
        } catch (err) {
          nextErrors[tab.id] = parseIpcError(err);
        }
      }),
    );
    setPreviews(nextPreviews);
    setErrors(nextErrors);
    setLoading(false);
  }, [inTauri, openTabs]);

  useEffect(() => {
    void loadDiffs();
  }, [loadDiffs, reloadKey]);

  const selected =
    openTabs.find((tab) => tab.id === selectedId) ??
    unsavedTabs[0] ??
    openTabs[0] ??
    null;

  const totals = Object.values(previews).reduce(
    (acc, preview) => ({
      added: acc.added + preview.result.added,
      removed: acc.removed + preview.result.removed,
      modified: acc.modified + preview.result.modified,
    }),
    { added: 0, removed: 0, modified: 0 },
  );

  const renderFileItem = (tab: ChangesTab) => {
    const preview = previews[tab.id];
    const unsaved = isUnsaved(tab);
    return (
      <button
        key={tab.id}
        type="button"
        className={`changes-item ${selected?.id === tab.id ? "active" : ""}`}
        onClick={() => setSelectedId(tab.id)}
      >
        <span className="changes-item-top">
          <span className="changes-name">{tab.name}</span>
          <span
            className={`changes-status ${unsaved ? "unsaved" : "saved"}`}
          >
            {unsaved ? "Unsaved changes" : tab.path === null ? "Empty buffer" : "Saved"}
          </span>
        </span>
        <span className="changes-path" title={tab.path ?? undefined}>
          {tab.path ?? "Not saved to disk yet"}
        </span>
        {preview && !preview.result.identical && (
          <span className="changes-stat">
            <span className="diff-chip added">+{preview.result.added}</span>
            <span className="diff-chip removed">−{preview.result.removed}</span>
            <span className="diff-chip modified">~{preview.result.modified}</span>
          </span>
        )}
      </button>
    );
  };

  const renderDetail = () => {
    if (!selected) {
      return (
        <div className="explorer-muted">
          Open a file to review its changes against the saved version.
        </div>
      );
    }

    if (!inTauri) {
      return (
        <div className="explorer-muted">
          Change previews require running inside the SysDeck app.
        </div>
      );
    }

    if (selected.path === null) {
      return (
        <div className="explorer-muted">
          <strong>{selected.name}</strong> has never been saved, so there is no
          saved version to compare it with. Save it with Save As to create one.
        </div>
      );
    }

    if (!isUnsaved(selected)) {
      return (
        <div className="explorer-muted">
          No unsaved changes: this tab matches{" "}
          <span className="changes-path-inline">{selected.path}</span> on disk.
        </div>
      );
    }

    if (errors[selected.id]) {
      return (
        <div className="error-bar" role="alert">
          <span>{errors[selected.id]}</span>
          <button
            type="button"
            className="mini-btn"
            onClick={() => setReloadKey((key) => key + 1)}
          >
            Retry
          </button>
        </div>
      );
    }

    const preview = previews[selected.id];
    if (!preview) {
      return (
        <div className="explorer-muted">
          {loading ? "Comparing with the saved file..." : "No preview loaded."}
        </div>
      );
    }

    return <DiffView preview={preview} />;
  };

  return (
    <section className="editor-area changes-area" aria-label="Change Preview">
      <div className="backup-header">
        <div className="backup-title">
          <strong>Unsaved Changes</strong>
          <span className="backup-subtitle">
            {unsavedTabs.length === 0
              ? "No unsaved buffers"
              : `${unsavedTabs.length} file${unsavedTabs.length === 1 ? "" : "s"} with unsaved changes • +${totals.added} −${totals.removed} ~${totals.modified}`}
          </span>
        </div>
        <div className="backup-actions">
          <button
            type="button"
            className="mini-btn"
            onClick={() => setReloadKey((key) => key + 1)}
            disabled={loading}
          >
            {loading ? "Comparing..." : "Refresh"}
          </button>
          <button type="button" className="mini-btn" onClick={onClose}>
            Back to editor
          </button>
        </div>
      </div>

      <div className="changes-note">
        Preview only. Nothing here is saved, applied, or reverted — use the
        editor to write changes.
      </div>

      <div className="changes-body">
        <div className="changes-list">
          <div className="changes-group-title">
            Unsaved changes ({unsavedTabs.length})
          </div>
          {unsavedTabs.length === 0 ? (
            <div className="explorer-muted">
              Every open editor matches the file saved on disk.
            </div>
          ) : (
            unsavedTabs.map(renderFileItem)
          )}

          <div className="changes-group-title">
            Saved — no changes ({cleanTabs.length})
          </div>
          {cleanTabs.length === 0 ? (
            <div className="explorer-muted">No clean open files.</div>
          ) : (
            cleanTabs.map(renderFileItem)
          )}
        </div>

        <div className="changes-detail">
          {selected && (
            <div className="changes-detail-head">
              <span className="changes-detail-name">{selected.name}</span>
              <button
                type="button"
                className="mini-btn"
                onClick={() => onSelectTab(selected.id)}
              >
                Open in editor
              </button>
            </div>
          )}
          {renderDetail()}
        </div>
      </div>
    </section>
  );
}
