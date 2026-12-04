import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  detectLanguage,
  findMatchIndices,
  highlightCodeToHtml,
  languageLabel,
} from "./highlight";
import { TerminalPanel } from "./TerminalPanel";
import { BackupPanel } from "./BackupPanel";
import { ChangesPanel } from "./ChangesPanel";
import { TestReportPanel, type TestReport } from "./TestReportPanel";
import { NixosPanel } from "./NixosPanel";
import { HyprlandPanel } from "./HyprlandPanel";
import {
  AdvancedDetails,
  ConceptHelp,
  ErrorNotice,
  ScopeBadge,
} from "./Explain";
import { explainError } from "./explanations";
import { findUnsavedTabForPath, isTabDirty } from "./tabState";
import "./App.css";

type NavSection =
  | "explorer"
  | "changes"
  | "nixos"
  | "hyprland"
  | "backups"
  | "settings";
type EntryKind = "directory" | "file" | "symlink" | "brokenSymlink" | "other";
type TextEncoding = "utf8" | "utf8Bom" | "utf16Le" | "utf16Be" | "latin1";
type LineEnding = "lf" | "crlf" | "cr" | "mixed";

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

interface FileContentResponse {
  path: string;
  name: string;
  content: string;
  size: number;
  modifiedUnixSecs: number | null;
  permissions: string;
  encoding: TextEncoding;
  lineEnding: LineEnding;
  warnings: string[];
}

interface SaveFileResponse {
  path: string;
  name: string;
  size: number;
  modifiedUnixSecs: number | null;
  permissions: string;
  preservedPermissions: boolean;
  encoding: TextEncoding;
  lineEnding: LineEnding;
}

interface OpenFileTab {
  id: string;
  path: string | null;
  name: string;
  content: string;
  savedContent: string;
  size: number;
  modifiedUnixSecs: number | null;
  permissions: string;
  encoding: TextEncoding;
  lineEnding: LineEnding;
  warnings: string[];
}

interface PermissionPrompt {
  tabId: string;
  targetPath: string;
  message: string;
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
  { id: "changes", label: "Unsaved Changes", short: "CHG" },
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

interface BannerError {
  code: string | null;
  message: string;
  /** Plain-language context about what did or did not happen. */
  context?: string;
}

function parseIpcError(err: unknown): BannerError {
  if (typeof err === "object" && err !== null) {
    const obj = err as { code?: unknown; message?: unknown };
    return {
      code: typeof obj.code === "string" ? obj.code : null,
      message: "message" in obj ? String(obj.message) : String(err),
    };
  }
  return { code: null, message: String(err) };
}

function formatEncodingLabel(enc: TextEncoding): string {
  switch (enc) {
    case "utf8":
      return "UTF-8";
    case "utf8Bom":
      return "UTF-8 BOM";
    case "utf16Le":
      return "UTF-16 LE";
    case "utf16Be":
      return "UTF-16 BE";
    case "latin1":
      return "ISO-8859-1";
  }
}

function formatLineEndingLabel(le: LineEnding): string {
  switch (le) {
    case "lf":
      return "LF";
    case "crlf":
      return "CRLF";
    case "cr":
      return "CR";
    case "mixed":
      return "Mixed (LF)";
  }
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
  const [activeTabId, setActiveTabId] = useState<string | null>(null);
  const [dragActive, setDragActive] = useState(false);
  const [savingTabId, setSavingTabId] = useState<string | null>(null);
  const [saveAsTabId, setSaveAsTabId] = useState<string | null>(null);
  const [saveAsPath, setSaveAsPath] = useState("");
  const [confirmCloseTabId, setConfirmCloseTabId] = useState<string | null>(null);
  const [permissionPrompt, setPermissionPrompt] = useState<PermissionPrompt | null>(
    null,
  );
  const untitledCounterRef = useRef(1);
  const gutterRef = useRef<HTMLDivElement | null>(null);
  const highlightRef = useRef<HTMLPreElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  const [findOpen, setFindOpen] = useState(false);
  const [replaceOpen, setReplaceOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [replaceQuery, setReplaceQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [activeMatchIdx, setActiveMatchIdx] = useState(0);

  const [envSummary, setEnvSummary] = useState<EnvironmentSummary | null>(null);
  const [testReport, setTestReport] = useState<TestReport | null>(null);
  const [testing, setTesting] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [errorBanner, setErrorBanner] = useState<BannerError | null>(null);

  const activeFile = openTabs.find((t) => t.id === activeTabId) ?? null;
  const permissionExplanation = permissionPrompt
    ? explainError("PERMISSION_DENIED", permissionPrompt.message)
    : null;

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
        setErrorBanner({
          ...parseIpcError(err),
          context:
            "The folder could not be opened. Browsing never changes files, so nothing was modified.",
        });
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
        setActiveTabId(existing.id);
        return;
      }
      setErrorBanner(null);
      try {
        const loaded = await invoke<FileContentResponse>("read_file_content", {
          path: filePath,
        });
        const newTab: OpenFileTab = {
          id: loaded.path,
          path: loaded.path,
          name: loaded.name,
          content: loaded.content,
          savedContent: loaded.content,
          size: loaded.size,
          modifiedUnixSecs: loaded.modifiedUnixSecs,
          permissions: loaded.permissions,
          encoding: loaded.encoding,
          lineEnding: loaded.lineEnding,
          warnings: loaded.warnings,
        };
        setOpenTabs((prev) =>
          prev.some((t) => t.path === loaded.path) ? prev : [...prev, newTab],
        );
        setActiveTabId(newTab.id);
      } catch (err) {
        setErrorBanner({
          ...parseIpcError(err),
          context:
            "The file could not be opened. Opening a file only reads it, so nothing was modified.",
        });
      }
    },
    [inTauri, openTabs],
  );

  const createNewTab = useCallback(() => {
    const num = untitledCounterRef.current++;
    const id = `untitled-${num}`;
    const newTab: OpenFileTab = {
      id,
      path: null,
      name: `untitled-${num}.txt`,
      content: "",
      savedContent: "",
      size: 0,
      modifiedUnixSecs: null,
      permissions: "rw-r--r--",
      encoding: "utf8",
      lineEnding: "lf",
      warnings: [],
    };
    setOpenTabs((prev) => [...prev, newTab]);
    setActiveTabId(id);
    setPermissionPrompt(null);
  }, []);

  const openSaveAsForTab = useCallback(
    (tab: OpenFileTab) => {
      const defaultPath =
        tab.path ?? (currentDir ? `${currentDir.replace(/\/+$/, "")}/${tab.name}` : tab.name);
      setSaveAsTabId(tab.id);
      setSaveAsPath(defaultPath);
      setPermissionPrompt(null);
    },
    [currentDir],
  );

  const performSave = useCallback(
    async (tab: OpenFileTab, targetPath: string): Promise<boolean> => {
      if (!inTauri) {
        setErrorBanner({
          code: null,
          message: "Saving needs the SysDeck desktop app.",
          context: "Nothing was saved; the browser preview cannot write files.",
        });
        return false;
      }
      const trimmed = targetPath.trim();
      if (!trimmed) {
        setErrorBanner({
          code: null,
          message: "No save location was given.",
          context: "Nothing was saved; your edits are still in the tab.",
        });
        return false;
      }

      const conflict = findUnsavedTabForPath(openTabs, tab.id, trimmed);
      if (conflict) {
        setErrorBanner({
          code: null,
          message: `${trimmed} is already open in the tab "${conflict.name}" with unsaved edits.`,
          context:
            "Nothing was saved. Save or close that tab first, otherwise this write would discard its unsaved edits.",
        });
        return false;
      }

      const contentSnapshot = tab.content;
      setSavingTabId(tab.id);
      setErrorBanner(null);
      setPermissionPrompt(null);

      try {
        const res = await invoke<SaveFileResponse>("save_file_content", {
          path: trimmed,
          content: contentSnapshot,
          encoding: tab.encoding,
          lineEnding: tab.lineEnding,
        });

        setOpenTabs((prev) => {
          const withoutDuplicate = prev.filter(
            (t) => t.id === tab.id || t.path !== res.path,
          );
          return withoutDuplicate.map((t) =>
            t.id === tab.id
              ? {
                  ...t,
                  id: res.path,
                  path: res.path,
                  name: res.name,
                  savedContent: contentSnapshot,
                  size: res.size,
                  modifiedUnixSecs: res.modifiedUnixSecs,
                  permissions: res.permissions,
                  encoding: res.encoding,
                  lineEnding: res.lineEnding,
                }
              : t,
          );
        });
        setActiveTabId((curr) => (curr === tab.id ? res.path : curr));
        setSaveAsTabId(null);

        if (currentDir && res.path.startsWith(currentDir)) {
          void browseDirectory(currentDir);
        }
        return true;
      } catch (err) {
        const parsed = parseIpcError(err);
        if (parsed.code === "PERMISSION_DENIED") {
          setPermissionPrompt({
            tabId: tab.id,
            targetPath: trimmed,
            message: parsed.message,
          });
        } else {
          setErrorBanner({
            code: parsed.code,
            message: parsed.message,
            context: `${trimmed} was not saved. Your unsaved edits are still in the tab.`,
          });
        }
        return false;
      } finally {
        setSavingTabId(null);
      }
    },
    [inTauri, currentDir, browseDirectory, openTabs],
  );

  const handleSaveActive = useCallback(() => {
    if (!activeFile) return;
    if (!activeFile.path) {
      openSaveAsForTab(activeFile);
      return;
    }
    void performSave(activeFile, activeFile.path);
  }, [activeFile, openSaveAsForTab, performSave]);

  const forceCloseTab = useCallback(
    (id: string) => {
      setOpenTabs((prev) => {
        const next = prev.filter((t) => t.id !== id);
        if (activeTabId === id) {
          setActiveTabId(next.length > 0 ? next[next.length - 1].id : null);
        }
        return next;
      });
      if (confirmCloseTabId === id) setConfirmCloseTabId(null);
      if (saveAsTabId === id) setSaveAsTabId(null);
      if (permissionPrompt?.tabId === id) setPermissionPrompt(null);
    },
    [activeTabId, confirmCloseTabId, saveAsTabId, permissionPrompt],
  );

  const requestCloseTab = useCallback(
    (tab: OpenFileTab) => {
      if (isTabDirty(tab)) {
        setActiveTabId(tab.id);
        setConfirmCloseTabId(tab.id);
      } else {
        forceCloseTab(tab.id);
      }
    },
    [forceCloseTab],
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
      .catch((err) =>
        setErrorBanner({
          ...parseIpcError(err),
          context:
            "The starting folder could not be opened. Empty or unreadable folders are not an error in your files.",
        }),
      );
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

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      // The terminal needs its own keys: Ctrl+S is XOFF there, and Ctrl+F/H
      // must reach the shell instead of opening the editor's find bar.
      const target = e.target as Element | null;
      if (target?.closest?.(".terminal-shell")) return;

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (!activeFile) return;
        if (e.shiftKey) {
          openSaveAsForTab(activeFile);
        } else {
          handleSaveActive();
        }
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        if (!activeFile) return;
        e.preventDefault();
        setFindOpen(true);
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "h") {
        if (!activeFile) return;
        e.preventDefault();
        setFindOpen(true);
        setReplaceOpen(true);
      } else if (e.key === "Escape" && findOpen) {
        setFindOpen(false);
        setReplaceOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeFile, findOpen, handleSaveActive, openSaveAsForTab]);

  const updateActiveContent = useCallback(
    (nextContent: string) => {
      if (!activeFile) return;
      setOpenTabs((prev) =>
        prev.map((t) =>
          t.id === activeFile.id ? { ...t, content: nextContent } : t,
        ),
      );
    },
    [activeFile],
  );

  const activeLanguage = useMemo(
    () => (activeFile ? detectLanguage(activeFile.name) : "plaintext"),
    [activeFile],
  );

  const matchIndices = useMemo(() => {
    if (!activeFile || !findOpen || !searchQuery) return [];
    return findMatchIndices(activeFile.content, searchQuery, caseSensitive);
  }, [activeFile, findOpen, searchQuery, caseSensitive]);

  const safeMatchIdx =
    matchIndices.length > 0 ? activeMatchIdx % matchIndices.length : 0;

  const highlightedHtml = useMemo(() => {
    if (!activeFile) return "";
    return highlightCodeToHtml(
      activeFile.content,
      activeLanguage,
      findOpen ? searchQuery : "",
      caseSensitive,
      safeMatchIdx,
    );
  }, [activeFile, activeLanguage, findOpen, searchQuery, caseSensitive, safeMatchIdx]);

  const jumpToMatch = (idx: number) => {
    if (matchIndices.length === 0 || !textareaRef.current || !activeFile) return;
    const wrapped = (idx + matchIndices.length) % matchIndices.length;
    setActiveMatchIdx(wrapped);
    const start = matchIndices[wrapped];
    const end = start + searchQuery.length;
    const el = textareaRef.current;
    el.focus();
    el.setSelectionRange(start, end);
    const lineNum = activeFile.content.slice(0, start).split("\n").length - 1;
    el.scrollTop = Math.max(0, lineNum * 19.375 - el.clientHeight / 3);
  };

  const handleTestConfiguration = useCallback(async () => {
    if (!activeFile) return;
    if (!inTauri) {
      setErrorBanner({
        code: null,
        message: "Configuration tests need the SysDeck desktop app.",
        context: "Nothing was run and no file was changed.",
      });
      return;
    }
    const path = activeFile.path ?? activeFile.name;
    setTesting(true);
    setErrorBanner(null);
    try {
      const report = await invoke<TestReport>("test_configuration", {
        files: [{ path, content: activeFile.content }],
      });
      setTestReport(report);
    } catch (err) {
      setErrorBanner({
        ...parseIpcError(err),
        context: `The configuration test for ${path} could not run. Testing only reads the open tab, so no file was changed.`,
      });
    } finally {
      setTesting(false);
    }
  }, [activeFile, inTauri]);

  const handleReplaceOne = () => {
    if (!activeFile || matchIndices.length === 0 || !searchQuery) return;
    const start = matchIndices[safeMatchIdx];
    const end = start + searchQuery.length;
    const next =
      activeFile.content.slice(0, start) +
      replaceQuery +
      activeFile.content.slice(end);
    updateActiveContent(next);
  };

  const handleRestored = useCallback(
    (restoredPath: string) => {
      const tab = openTabs.find((t) => t.path === restoredPath);
      if (!tab) return;
      if (isTabDirty(tab)) {
        setNotice(
          `Restored ${restoredPath} on disk. The open tab has unsaved edits and was not reloaded.`,
        );
        return;
      }
      invoke<FileContentResponse>("read_file_content", { path: restoredPath })
        .then((loaded) => {
          setOpenTabs((prev) =>
            prev.map((t) =>
              t.path === restoredPath
                ? {
                    ...t,
                    content: loaded.content,
                    savedContent: loaded.content,
                    size: loaded.size,
                    modifiedUnixSecs: loaded.modifiedUnixSecs,
                    permissions: loaded.permissions,
                    encoding: loaded.encoding,
                    lineEnding: loaded.lineEnding,
                    warnings: loaded.warnings,
                  }
                : t,
            ),
          );
          setNotice(`Restored ${restoredPath} from backup.`);
        })
        .catch((err) =>
          setErrorBanner({
            ...parseIpcError(err),
            context:
              "The restored file could not be reopened in the editor. The restore result itself is unchanged.",
          }),
        );
    },
    [openTabs],
  );

  const handleReplaceAll = () => {
    if (!activeFile || matchIndices.length === 0 || !searchQuery) return;
    let next = "";
    let cursor = 0;
    for (const start of matchIndices) {
      next += activeFile.content.slice(cursor, start) + replaceQuery;
      cursor = start + searchQuery.length;
    }
    next += activeFile.content.slice(cursor);
    updateActiveContent(next);
    setActiveMatchIdx(0);
  };

  const envLabel = envSummary
    ? [
        envSummary.distros[0]?.name ?? "Linux",
        envSummary.desktops[0]?.name ?? "Desktop",
      ].join(" • ")
    : "Linux • Preview";

  const activeDirty = activeFile ? isTabDirty(activeFile) : false;
  const lineCount = activeFile ? activeFile.content.split("\n").length : 0;
  // Only show a report for the file it was produced for; switching tabs hides it.
  const visibleTestReport =
    testReport &&
    activeFile &&
    testReport.files[0]?.path === (activeFile.path ?? activeFile.name)
      ? testReport
      : null;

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
        <ErrorNotice
          code={errorBanner.code}
          message={errorBanner.message}
          context={errorBanner.context}
          onDismiss={() => setErrorBanner(null)}
        />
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
                  const isActive = activeFile?.path === entry.path;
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
                          setErrorBanner({
                            code: null,
                            message:
                              entry.error ??
                              `${entry.name} cannot be opened.`,
                            context:
                              "The entry is broken or unreadable. Browsing never changes files, so nothing was modified.",
                          });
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
          {activeNav === "backups" ? (
            <BackupPanel
              activePath={activeFile?.path ?? null}
              activeDirty={activeFile ? isTabDirty(activeFile) : false}
              activeContent={activeFile?.content ?? null}
              onRestored={handleRestored}
              onClose={() => setActiveNav("explorer")}
            />
          ) : activeNav === "nixos" ? (
            <NixosPanel
              inTauri={inTauri}
              onClose={() => setActiveNav("explorer")}
            />
          ) : activeNav === "hyprland" ? (
            <HyprlandPanel
              inTauri={inTauri}
              onClose={() => setActiveNav("explorer")}
            />
          ) : activeNav === "changes" ? (
            <ChangesPanel
              openTabs={openTabs}
              activeTabId={activeTabId}
              inTauri={inTauri}
              onSelectTab={(tabId) => {
                setActiveTabId(tabId);
                setActiveNav("explorer");
              }}
              onClose={() => setActiveNav("explorer")}
            />
          ) : (
          <section className="editor-area" aria-label="Editor Workspace">
            <div className="tab-bar" role="tablist">
              {openTabs.map((file) => {
                const isActive = file.id === activeTabId;
                const dirty = isTabDirty(file);
                return (
                  <div
                    key={file.id}
                    role="tab"
                    aria-selected={isActive}
                    title={file.path ?? "Unsaved file"}
                    className={`editor-tab ${isActive ? "active" : ""} ${dirty ? "dirty" : ""}`}
                    onClick={() => setActiveTabId(file.id)}
                  >
                    {dirty && (
                      <span className="dirty-dot" title="Unsaved changes">
                        •
                      </span>
                    )}
                    <span>{file.name}</span>
                    <button
                      type="button"
                      className="tab-close"
                      aria-label={`Close ${file.name}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        requestCloseTab(file);
                      }}
                    >
                      ×
                    </button>
                  </div>
                );
              })}
              <button
                type="button"
                className="tab-new-btn"
                onClick={createNewTab}
                title="New empty file tab"
              >
                + New
              </button>
            </div>

            {activeFile && (
              <div className="editor-toolbar">
                <div className="editor-toolbar-path">
                  <span>{activeFile.path ?? "Unsaved buffer"}</span>
                  {activeDirty && (
                    <span className="dirty-badge">Unsaved changes</span>
                  )}
                  <ScopeBadge scope="file" />
                  <ConceptHelp concept="config-file" />
                </div>
                <div className="editor-toolbar-actions">
                  <button
                    type="button"
                    className="test-btn"
                    disabled={testing || !inTauri}
                    onClick={() => void handleTestConfiguration()}
                    title="Run the read-only configuration checks on this buffer"
                  >
                    {testing ? "Testing…" : "Test Configuration"}
                  </button>
                  <span className="meta-pill">{languageLabel(activeLanguage)}</span>
                  <span className="meta-pill">
                    {formatEncodingLabel(activeFile.encoding)}
                  </span>
                  <span className="meta-pill">
                    {formatLineEndingLabel(activeFile.lineEnding)}
                  </span>
                  <button
                    type="button"
                    className={`mini-btn ${findOpen ? "active" : ""}`}
                    onClick={() => {
                      setFindOpen((v) => !v);
                      if (findOpen) setReplaceOpen(false);
                    }}
                    title="Find & Replace (Ctrl+F / Ctrl+H)"
                  >
                    Find
                  </button>
                  <button
                    type="button"
                    className="mini-btn"
                    disabled={
                      savingTabId === activeFile.id ||
                      (!activeDirty && activeFile.path !== null)
                    }
                    onClick={handleSaveActive}
                    title="Save (Ctrl+S)"
                  >
                    {savingTabId === activeFile.id ? "Saving..." : "Save"}
                  </button>
                  <button
                    type="button"
                    className="mini-btn"
                    disabled={savingTabId === activeFile.id}
                    onClick={() => openSaveAsForTab(activeFile)}
                    title="Save As (Ctrl+Shift+S)"
                  >
                    Save As
                  </button>
                </div>
              </div>
            )}

            {visibleTestReport && <TestReportPanel report={visibleTestReport} />}

            {activeFile && activeFile.warnings.length > 0 && (
              <div className="notice-bar">
                <span>{activeFile.warnings.join(" ")}</span>
                <button
                  type="button"
                  className="notice-dismiss"
                  onClick={() =>
                    setOpenTabs((prev) =>
                      prev.map((t) =>
                        t.id === activeFile.id ? { ...t, warnings: [] } : t,
                      ),
                    )
                  }
                  aria-label="Dismiss file warnings"
                >
                  ×
                </button>
              </div>
            )}

            {activeFile && findOpen && (
              <div className="find-bar">
                <div className="find-row">
                  <input
                    type="text"
                    className="explorer-path-input find-input"
                    value={searchQuery}
                    onChange={(e) => {
                      setSearchQuery(e.target.value);
                      setActiveMatchIdx(0);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        jumpToMatch(e.shiftKey ? safeMatchIdx - 1 : safeMatchIdx + 1);
                      }
                    }}
                    placeholder="Find in file..."
                    autoFocus
                  />
                  <span className="find-count">
                    {searchQuery
                      ? matchIndices.length > 0
                        ? `${safeMatchIdx + 1} / ${matchIndices.length}`
                        : "0 matches"
                      : "—"}
                  </span>
                  <button
                    type="button"
                    className={`mini-btn ${caseSensitive ? "active" : ""}`}
                    onClick={() => setCaseSensitive((v) => !v)}
                    title="Match case"
                  >
                    Aa
                  </button>
                  <button
                    type="button"
                    className="mini-btn"
                    disabled={matchIndices.length === 0}
                    onClick={() => jumpToMatch(safeMatchIdx - 1)}
                    title="Previous match"
                  >
                    Prev
                  </button>
                  <button
                    type="button"
                    className="mini-btn"
                    disabled={matchIndices.length === 0}
                    onClick={() => jumpToMatch(safeMatchIdx + 1)}
                    title="Next match"
                  >
                    Next
                  </button>
                  <button
                    type="button"
                    className={`mini-btn ${replaceOpen ? "active" : ""}`}
                    onClick={() => setReplaceOpen((v) => !v)}
                    title="Toggle Replace"
                  >
                    Replace
                  </button>
                  <button
                    type="button"
                    className="tab-close"
                    onClick={() => {
                      setFindOpen(false);
                      setReplaceOpen(false);
                    }}
                    aria-label="Close find bar"
                  >
                    ×
                  </button>
                </div>
                {replaceOpen && (
                  <div className="find-row">
                    <input
                      type="text"
                      className="explorer-path-input find-input"
                      value={replaceQuery}
                      onChange={(e) => setReplaceQuery(e.target.value)}
                      placeholder="Replace with..."
                    />
                    <button
                      type="button"
                      className="mini-btn"
                      disabled={matchIndices.length === 0}
                      onClick={handleReplaceOne}
                    >
                      Replace
                    </button>
                    <button
                      type="button"
                      className="mini-btn"
                      disabled={matchIndices.length === 0}
                      onClick={handleReplaceAll}
                    >
                      Replace All
                    </button>
                  </div>
                )}
              </div>
            )}

            {activeFile && saveAsTabId === activeFile.id && (
              <form
                className="save-as-bar"
                onSubmit={(e) => {
                  e.preventDefault();
                  void performSave(activeFile, saveAsPath);
                }}
              >
                <span className="save-as-label">Save As:</span>
                <input
                  type="text"
                  className="explorer-path-input save-as-input"
                  value={saveAsPath}
                  onChange={(e) => setSaveAsPath(e.target.value)}
                  placeholder="/path/to/save-file"
                  autoFocus
                />
                <button type="submit" className="mini-btn">
                  Write File
                </button>
                <button
                  type="button"
                  className="mini-btn"
                  onClick={() => setSaveAsTabId(null)}
                >
                  Cancel
                </button>
              </form>
            )}

            {activeFile &&
              permissionPrompt?.tabId === activeFile.id &&
              permissionExplanation && (
              <div className="permission-prompt" role="alert">
                <div className="permission-prompt-text">
                  <strong>{permissionExplanation.title}</strong>
                  <span>
                    {permissionExplanation.plain} Your edits are still here in
                    this tab and have not been written to disk. SysDeck does not
                    take administrator rights on its own. Choose how to proceed:
                  </span>
                  <span>{permissionExplanation.nextStep}</span>
                  <AdvancedDetails summary="Technical details">
                    <code className="plain-error-tech">
                      {permissionExplanation.technical}
                    </code>
                  </AdvancedDetails>
                </div>
                <div className="permission-prompt-actions">
                  <button
                    type="button"
                    className="mini-btn"
                    onClick={() => openSaveAsForTab(activeFile)}
                  >
                    Save As...
                  </button>
                  <button
                    type="button"
                    className="mini-btn"
                    onClick={() =>
                      void performSave(activeFile, permissionPrompt.targetPath)
                    }
                  >
                    Retry
                  </button>
                  <button
                    type="button"
                    className="mini-btn"
                    onClick={() => setPermissionPrompt(null)}
                  >
                    Keep Editing
                  </button>
                </div>
              </div>
            )}

            {activeFile && confirmCloseTabId === activeFile.id && (
              <div className="close-confirm-bar" role="alert">
                <span>
                  Discard unsaved changes to <strong>{activeFile.name}</strong>?
                </span>
                <div className="permission-prompt-actions">
                  <button
                    type="button"
                    className="mini-btn"
                    onClick={async () => {
                      if (!activeFile.path) {
                        setConfirmCloseTabId(null);
                        openSaveAsForTab(activeFile);
                        return;
                      }
                      const ok = await performSave(activeFile, activeFile.path);
                      if (ok) forceCloseTab(activeFile.id);
                    }}
                  >
                    Save & Close
                  </button>
                  <button
                    type="button"
                    className="mini-btn danger-btn"
                    onClick={() => forceCloseTab(activeFile.id)}
                  >
                    Discard
                  </button>
                  <button
                    type="button"
                    className="mini-btn"
                    onClick={() => setConfirmCloseTabId(null)}
                  >
                    Cancel
                  </button>
                </div>
              </div>
            )}

            {activeFile ? (
              <div className="editor-workspace-grid">
                <div className="editor-gutter" ref={gutterRef} aria-hidden="true">
                  {Array.from({ length: lineCount }, (_, index) => (
                    <div key={index} className="gutter-line">
                      {index + 1}
                    </div>
                  ))}
                </div>
                <div className="editor-stack">
                  <pre
                    ref={highlightRef}
                    className="editor-highlight"
                    aria-hidden="true"
                    dangerouslySetInnerHTML={{ __html: highlightedHtml }}
                  />
                  <textarea
                    ref={textareaRef}
                    className="editor-textarea editor-textarea-overlay"
                    value={activeFile.content}
                    spellCheck={false}
                    wrap="off"
                    aria-label={`Editor for ${activeFile.name}`}
                    onScroll={(e) => {
                      if (gutterRef.current) {
                        gutterRef.current.scrollTop = e.currentTarget.scrollTop;
                      }
                      if (highlightRef.current) {
                        highlightRef.current.scrollTop = e.currentTarget.scrollTop;
                        highlightRef.current.scrollLeft = e.currentTarget.scrollLeft;
                      }
                    }}
                    onChange={(e) => updateActiveContent(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Tab") {
                        e.preventDefault();
                        const el = e.currentTarget;
                        const start = el.selectionStart;
                        const end = el.selectionEnd;
                        const updated =
                          activeFile.content.slice(0, start) +
                          "  " +
                          activeFile.content.slice(end);
                        updateActiveContent(updated);
                        requestAnimationFrame(() => {
                          el.selectionStart = start + 2;
                          el.selectionEnd = start + 2;
                        });
                      }
                    }}
                  />
                </div>
              </div>
            ) : (
              <div className="editor-empty">
                <strong>No file open</strong>
                <span>
                  Click or drag a file from the Explorer, drop a file/folder
                  into the window, or click + New.
                </span>
              </div>
            )}
          </section>
          )}

          <section
            className={`terminal-panel ${terminalOpen ? "open" : "collapsed"}`}
            aria-label="Terminal Panel"
          >
            <TerminalPanel
              open={terminalOpen}
              cwd={currentDir}
              onToggleCollapse={() => setTerminalOpen((v) => !v)}
            />
          </section>
        </main>
      </div>

      <footer className="statusbar">
        <span>
          {activeFile
            ? `${activeFile.path ?? activeFile.name} • ${formatBytes(activeFile.size)} • ${activeFile.permissions} • ${formatEncodingLabel(activeFile.encoding)} • ${formatLineEndingLabel(activeFile.lineEnding)}${activeDirty ? " • Modified" : ""}`
            : currentDir
              ? `Browsing ${currentDir}`
              : "File explorer & editor"}
        </span>
        <span>Section: {activeNav}</span>
      </footer>
    </div>
  );
}
