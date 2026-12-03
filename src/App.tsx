import { useCallback, useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import "./App.css";

type NavSection = "explorer" | "nixos" | "hyprland" | "backups" | "settings";
type EntryKind = "directory" | "file" | "symlink" | "brokenSymlink" | "other";

interface FileEntry {
  name: string;
  path: string;
  kind: EntryKind;
  isDir: boolean;
  size: number;
  modifiedUnixSecs: number | null;
  permissions: string;
  readable: boolean;
  symlinkTarget: string | null;
  error: string | null;
}

interface DirectoryListing {
  path: string;
  parent: string | null;
  entries: FileEntry[];
  truncated: boolean;
  limit: number;
  warnings: string[];
}

interface OpenFileTab {
  path: string;
  name: string;
  content: string;
  size: number;
  modifiedUnixSecs: number | null;
  permissions: string;
}

interface EnvironmentSummary {
  appName: string;
  version: string;
  distros: { id: string; name: string; version: string | null }[];
  desktops: { id: string; name: string; sessionType: string | null }[];
}

interface SettingsLoadResult {
  notice: string | null;
}

const NAV_ITEMS: { id: NavSection; label: string; short: string }[] = [
  { id: "explorer", label: "File Explorer", short: "FS" },
  { id: "nixos", label: "NixOS", short: "NIX" },
  { id: "hyprland", label: "Hyprland", short: "HYP" },
  { id: "backups", label: "Backups", short: "BKP" },
  { id: "settings", label: "Settings", short: "SET" },
];

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatTime(secs: number | null): string {
  if (secs === null) return "—";
  return new Date(secs * 1000).toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function kindBadge(kind: EntryKind): string {
  switch (kind) {
    case "directory":
      return "DIR";
    case "file":
      return "FILE";
    case "symlink":
      return "LNK";
    case "brokenSymlink":
      return "BRK";
    default:
      return "OTH";
  }
}

function formatIpcError(err: unknown): string {
  if (typeof err === "object" && err !== null && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

export function App() {
  const inTauri = isTauri();
  const [activeNav, setActiveNav] = useState<NavSection>("explorer");
  const [explorerOpen, setExplorerOpen] = useState(true);
  const [terminalOpen, setTerminalOpen] = useState(true);

  const [currentDir, setCurrentDir] = useState("");
  const [pathInput, setPathInput] = useState("");
  const [listing, setListing] = useState<DirectoryListing | null>(null);
  const [dirLoading, setDirLoading] = useState(false);

  const [openTabs, setOpenTabs] = useState<OpenFileTab[]>([]);
  const [activeTabPath, setActiveTabPath] = useState<string | null>(null);
  const [dragActive, setDragActive] = useState(false);

  const [envSummary, setEnvSummary] = useState<EnvironmentSummary | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);

  const browseDirectory = useCallback(
    async (targetPath: string) => {
      if (!inTauri || !targetPath.trim()) return;
      setDirLoading(true);
      setErrorBanner(null);
      try {
        const res = await invoke<DirectoryListing>("list_directory", {
          path: targetPath,
          limit: null,
        });
        setListing(res);
        setCurrentDir(res.path);
        setPathInput(res.path);
      } catch (err) {
        setErrorBanner(formatIpcError(err));
      } finally {
        setDirLoading(false);
      }
    },
    [inTauri],
  );

  const openFile = useCallback(
    async (filePath: string) => {
      if (!inTauri) return;
      const existing = openTabs.find((t) => t.path === filePath);
      if (existing) {
        setActiveTabPath(filePath);
        return;
      }
      setErrorBanner(null);
      try {
        const loaded = await invoke<OpenFileTab>("read_file_content", {
          path: filePath,
        });
        setOpenTabs((prev) =>
          prev.some((t) => t.path === loaded.path) ? prev : [...prev, loaded],
        );
        setActiveTabPath(loaded.path);
      } catch (err) {
        setErrorBanner(formatIpcError(err));
      }
    },
    [inTauri, openTabs],
  );

  useEffect(() => {
    if (!inTauri) return;

    invoke<EnvironmentSummary>("get_environment_summary")
      .then(setEnvSummary)
      .catch(() => {});

    invoke<SettingsLoadResult>("load_settings")
      .then((res) => {
        if (res.notice) setNotice(res.notice);
      })
      .catch(() => {});

    invoke<string>("get_initial_browse_dir")
      .then((dir) => {
        void browseDirectory(dir);
      })
      .catch((err) => setErrorBanner(formatIpcError(err)));
  }, [inTauri, browseDirectory]);

  useEffect(() => {
    if (!inTauri) return;
    let unlisten: (() => void) | undefined;

    getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === "over" || event.payload.type === "enter") {
          setDragActive(true);
        } else if (event.payload.type === "leave") {
          setDragActive(false);
        } else if (event.payload.type === "drop") {
          setDragActive(false);
          for (const droppedPath of event.payload.paths) {
            void invoke<DirectoryListing>("list_directory", {
              path: droppedPath,
              limit: null,
            })
              .then((res) => {
                setListing(res);
                setCurrentDir(res.path);
                setPathInput(res.path);
                setExplorerOpen(true);
              })
              .catch(() => {
                void openFile(droppedPath);
              });
          }
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      if (unlisten) unlisten();
    };
  }, [inTauri, openFile]);

  const closeTab = (path: string) => {
    setOpenTabs((prev) => {
      const next = prev.filter((t) => t.path !== path);
      if (activeTabPath === path) {
        setActiveTabPath(next.length > 0 ? next[next.length - 1].path : null);
      }
      return next;
    });
  };

  const activeFile = openTabs.find((t) => t.path === activeTabPath) ?? null;

  const envLabel = envSummary
    ? [
        envSummary.distros[0]?.name ?? "Linux",
        envSummary.desktops[0]?.name ?? "Desktop",
      ].join(" • ")
    : "Linux • Preview";

  return (
    <div className="shell-root">
      <header className="titlebar">
        <div className="titlebar-left">
          <div className="brand">
            <span className="brand-dot" />
            <span>SysDeck</span>
          </div>
          <span className="env-pill">{envLabel}</span>
        </div>
        <div className="titlebar-right">
          <button
            type="button"
            className={`icon-btn ${explorerOpen ? "active" : ""}`}
            onClick={() => setExplorerOpen((v) => !v)}
          >
            Explorer
          </button>
          <button
            type="button"
            className={`icon-btn ${terminalOpen ? "active" : ""}`}
            onClick={() => setTerminalOpen((v) => !v)}
          >
            Terminal
          </button>
        </div>
      </header>

      {notice && (
        <div className="notice-bar">
          <span>{notice}</span>
          <button
            type="button"
            className="notice-dismiss"
            onClick={() => setNotice(null)}
            aria-label="Dismiss notice"
          >
            ×
          </button>
        </div>
      )}

      {errorBanner && (
        <div className="error-bar">
          <span>{errorBanner}</span>
          <button
            type="button"
            className="notice-dismiss"
            onClick={() => setErrorBanner(null)}
            aria-label="Dismiss error"
          >
            ×
          </button>
        </div>
      )}

      <div className="workspace-body">
        <nav className="nav-rail" aria-label="Primary Navigation">
          {NAV_ITEMS.map((item) => (
            <button
              key={item.id}
              type="button"
              title={item.label}
              className={`nav-item ${activeNav === item.id ? "active" : ""}`}
              onClick={() => {
                if (item.id === "explorer" && activeNav === "explorer") {
                  setExplorerOpen((v) => !v);
                } else {
                  setActiveNav(item.id);
                  if (item.id === "explorer") {
                    setExplorerOpen(true);
                  }
                }
              }}
            >
              {item.short}
            </button>
          ))}
        </nav>

        {explorerOpen && (
          <aside className="explorer-panel" aria-label="File Explorer">
            <div className="panel-header">
              <span>Explorer</span>
              <div className="explorer-actions">
                <button
                  type="button"
                  className="mini-btn"
                  disabled={!listing?.parent || dirLoading}
                  onClick={() => {
                    if (listing?.parent) void browseDirectory(listing.parent);
                  }}
                  title="Parent directory"
                >
                  Up
                </button>
                <button
                  type="button"
                  className="mini-btn"
                  disabled={dirLoading}
                  onClick={() => {
                    void invoke<string>("get_initial_browse_dir")
                      .then((dir) => browseDirectory(dir))
                      .catch(() => {});
                  }}
                  title="Home directory"
                >
                  Home
                </button>
                <button
                  type="button"
                  className="tab-close"
                  onClick={() => setExplorerOpen(false)}
                  aria-label="Close explorer"
                >
                  ×
                </button>
              </div>
            </div>

            <form
              className="explorer-path-form"
              onSubmit={(e) => {
                e.preventDefault();
                void browseDirectory(pathInput);
              }}
            >
              <input
                type="text"
                className="explorer-path-input"
                value={pathInput}
                onChange={(e) => setPathInput(e.target.value)}
                placeholder="/path/to/browse"
              />
            </form>

            {listing && listing.warnings.length > 0 && (
              <div className="explorer-warning">
                {listing.warnings.join(" ")}
              </div>
            )}

            <div className="explorer-tree">
              {!inTauri ? (
                <div className="explorer-muted">
                  Launch via Tauri to browse the local filesystem.
                </div>
              ) : dirLoading && !listing ? (
                <div className="explorer-muted">Loading directory...</div>
              ) : listing && listing.entries.length === 0 ? (
                <div className="explorer-muted">Empty directory</div>
              ) : (
                listing?.entries.map((entry) => {
                  const isBroken = entry.kind === "brokenSymlink";
                  const isActive = activeTabPath === entry.path;
                  return (
                    <button
                      key={entry.path}
                      type="button"
                      draggable={!entry.isDir && entry.readable}
                      onDragStart={(e) => {
                        e.dataTransfer.setData("text/sysdeck-path", entry.path);
                      }}
                      title={
                        entry.error ??
                        (entry.symlinkTarget
                          ? `-> ${entry.symlinkTarget}`
                          : entry.path)
                      }
                      className={`tree-item ${isActive ? "active" : ""} ${isBroken ? "broken" : ""}`}
                      onClick={() => {
                        if (isBroken || !entry.readable) {
                          setErrorBanner(
                            entry.error ?? `Cannot open ${entry.name}`,
                          );
                          return;
                        }
                        if (entry.isDir) {
                          void browseDirectory(entry.path);
                        } else {
                          void openFile(entry.path);
                        }
                      }}
                    >
                      <div className="tree-item-main">
                        <span className={`tree-badge kind-${entry.kind}`}>
                          {kindBadge(entry.kind)}
                        </span>
                        <span className="tree-name">{entry.name}</span>
                      </div>
                      <div className="tree-item-meta">
                        <span>
                          {entry.isDir ? "—" : formatBytes(entry.size)}
                        </span>
                        <span>{entry.permissions}</span>
                        <span>{formatTime(entry.modifiedUnixSecs)}</span>
                      </div>
                    </button>
                  );
                })
              )}
            </div>
          </aside>
        )}

        <main
          className={`center-column ${dragActive ? "drag-active" : ""}`}
          onDragOver={(e) => {
            if (e.dataTransfer.types.includes("text/sysdeck-path")) {
              e.preventDefault();
              setDragActive(true);
            }
          }}
          onDragLeave={() => setDragActive(false)}
          onDrop={(e) => {
            setDragActive(false);
            const path = e.dataTransfer.getData("text/sysdeck-path");
            if (path) {
              e.preventDefault();
              void openFile(path);
            }
          }}
        >
          <section className="editor-area" aria-label="Editor Workspace">
            <div className="tab-bar" role="tablist">
              {openTabs.map((file) => {
                const isActive = file.path === activeTabPath;
                return (
                  <div
                    key={file.path}
                    role="tab"
                    aria-selected={isActive}
                    title={file.path}
                    className={`editor-tab ${isActive ? "active" : ""}`}
                    onClick={() => setActiveTabPath(file.path)}
                  >
                    <span>{file.name}</span>
                    <button
                      type="button"
                      className="tab-close"
                      aria-label={`Close ${file.name}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        closeTab(file.path);
                      }}
                    >
                      ×
                    </button>
                  </div>
                );
              })}
            </div>

            {activeFile ? (
              <div className="editor-surface">
                {activeFile.content.split("\n").map((line, index) => (
                  <div key={index} className="code-line">
                    <span className="line-num">{index + 1}</span>
                    <span className="line-text">{line || " "}</span>
                  </div>
                ))}
              </div>
            ) : (
              <div className="editor-empty">
                <strong>No file open</strong>
                <span>
                  Click or drag a file from the Explorer, or drop a file/folder
                  into the window.
                </span>
              </div>
            )}
          </section>

          <section
            className={`terminal-panel ${terminalOpen ? "open" : "collapsed"}`}
            aria-label="Terminal Panel"
          >
            <div className="terminal-header">
              <div className="terminal-title">
                <span>Terminal</span>
                <span className="tree-tag">placeholder</span>
              </div>
              <button
                type="button"
                className="icon-btn"
                onClick={() => setTerminalOpen((v) => !v)}
              >
                {terminalOpen ? "Collapse" : "Expand"}
              </button>
            </div>
            {terminalOpen && (
              <div className="terminal-body">
                <div>
                  <span className="terminal-prompt">sysdeck</span>:
                  {currentDir || "~"}$ _
                </div>
                <div style={{ marginTop: "6px", color: "var(--text-muted)" }}>
                  Integrated PTY terminal will be connected in a later phase.
                </div>
              </div>
            )}
          </section>
        </main>
      </div>

      <footer className="statusbar">
        <span>
          {activeFile
            ? `${activeFile.path} • ${formatBytes(activeFile.size)} • ${activeFile.permissions}`
            : currentDir
              ? `Browsing ${currentDir}`
              : "Read-only file explorer"}
        </span>
        <span>Section: {activeNav}</span>
      </footer>
    </div>
  );
}
