import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import "./App.css";

type NavSection = "explorer" | "nixos" | "hyprland" | "backups" | "settings";

interface PlaceholderFile {
  id: string;
  name: string;
  path: string;
  group: string;
  tag: string;
  content: string;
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

const PLACEHOLDER_FILES: PlaceholderFile[] = [
  {
    id: "flake.nix",
    name: "flake.nix",
    path: "/etc/nixos/flake.nix",
    group: "NixOS (/etc/nixos)",
    tag: "nix",
    content: `{
  description = "NixOS system configuration (placeholder)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }: {
    # Phase 1 UI placeholder — real file browsing & editing come later.
  };
}`,
  },
  {
    id: "configuration.nix",
    name: "configuration.nix",
    path: "/etc/nixos/configuration.nix",
    group: "NixOS (/etc/nixos)",
    tag: "nix",
    content: `{ pkgs, ... }:

{
  networking.hostName = "nixos-box";
  programs.hyprland.enable = true;
  system.stateVersion = "24.11";
}`,
  },
  {
    id: "hyprland.conf",
    name: "hyprland.conf",
    path: "~/.config/hypr/hyprland.conf",
    group: "Hyprland (~/.config/hypr)",
    tag: "conf",
    content: `# Hyprland configuration (placeholder)
monitor = ,preferred,auto,1

general {
    gaps_in = 4
    gaps_out = 8
    border_size = 2
}`,
  },
  {
    id: "monitors.conf",
    name: "monitors.conf",
    path: "~/.config/hypr/monitors.conf",
    group: "Hyprland (~/.config/hypr)",
    tag: "conf",
    content: `# Monitor layout (placeholder)
# Real validation & live Hyprland state will connect in later phases.`,
  },
];

const NAV_ITEMS: { id: NavSection; label: string; short: string }[] = [
  { id: "explorer", label: "File Explorer", short: "FS" },
  { id: "nixos", label: "NixOS", short: "NIX" },
  { id: "hyprland", label: "Hyprland", short: "HYP" },
  { id: "backups", label: "Backups", short: "BKP" },
  { id: "settings", label: "Settings", short: "SET" },
];

export function App() {
  const [activeNav, setActiveNav] = useState<NavSection>("explorer");
  const [explorerOpen, setExplorerOpen] = useState(true);
  const [terminalOpen, setTerminalOpen] = useState(true);
  const [openTabIds, setOpenTabIds] = useState<string[]>([
    "flake.nix",
    "hyprland.conf",
  ]);
  const [activeTabId, setActiveTabId] = useState<string | null>("flake.nix");
  const [envSummary, setEnvSummary] = useState<EnvironmentSummary | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri()) {
      return;
    }
    invoke<EnvironmentSummary>("get_environment_summary")
      .then(setEnvSummary)
      .catch(() => {
        // Ignore in shell preview if backend summary fails
      });
    invoke<SettingsLoadResult>("load_settings")
      .then((res) => {
        if (res.notice) {
          setNotice(res.notice);
        }
      })
      .catch(() => {
        // Ignore if unavailable
      });
  }, []);

  const openFileTab = (fileId: string) => {
    setOpenTabIds((prev) => (prev.includes(fileId) ? prev : [...prev, fileId]));
    setActiveTabId(fileId);
  };

  const closeTab = (fileId: string) => {
    setOpenTabIds((prev) => {
      const next = prev.filter((id) => id !== fileId);
      if (activeTabId === fileId) {
        setActiveTabId(next.length > 0 ? next[next.length - 1] : null);
      }
      return next;
    });
  };

  const activeFile =
    PLACEHOLDER_FILES.find((f) => f.id === activeTabId) ?? null;

  const groups = Array.from(new Set(PLACEHOLDER_FILES.map((f) => f.group)));

  const envLabel = envSummary
    ? [
        envSummary.distros[0]?.name ?? "Linux",
        envSummary.desktops[0]?.name ?? "Desktop",
      ].join(" • ")
    : "NixOS • Hyprland (Preview)";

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
              <span>{activeNav === "explorer" ? "Explorer" : activeNav}</span>
              <button
                type="button"
                className="tab-close"
                onClick={() => setExplorerOpen(false)}
                aria-label="Close explorer"
              >
                ×
              </button>
            </div>
            <div className="explorer-tree">
              {groups.map((group) => (
                <div key={group}>
                  <div className="tree-group-title">{group}</div>
                  {PLACEHOLDER_FILES.filter((f) => f.group === group).map(
                    (file) => (
                      <button
                        key={file.id}
                        type="button"
                        className={`tree-item ${activeTabId === file.id ? "active" : ""}`}
                        onClick={() => openFileTab(file.id)}
                      >
                        <span>{file.name}</span>
                        <span className="tree-tag">{file.tag}</span>
                      </button>
                    ),
                  )}
                </div>
              ))}
            </div>
          </aside>
        )}

        <main className="center-column">
          <section className="editor-area" aria-label="Editor Workspace">
            <div className="tab-bar" role="tablist">
              {openTabIds.map((id) => {
                const file = PLACEHOLDER_FILES.find((f) => f.id === id);
                if (!file) return null;
                const isActive = id === activeTabId;
                return (
                  <div
                    key={id}
                    role="tab"
                    aria-selected={isActive}
                    className={`editor-tab ${isActive ? "active" : ""}`}
                    onClick={() => setActiveTabId(id)}
                  >
                    <span>{file.name}</span>
                    <button
                      type="button"
                      className="tab-close"
                      aria-label={`Close ${file.name}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        closeTab(id);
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
                  Select a placeholder file from the Explorer sidebar to open a
                  tab.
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
                  <span className="terminal-prompt">azad@nixos</span>:~/config$
                  _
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
          {activeFile ? activeFile.path : "No active file"} • Read-only
          placeholder
        </span>
        <span>Section: {activeNav}</span>
      </footer>
    </div>
  );
}
