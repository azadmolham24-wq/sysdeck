import { useCallback, useEffect, useRef, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

/** Metadata returned by `create_terminal_session`. */
interface TerminalSessionInfo {
  id: string;
  shell: string;
  cwd: string;
  cols: number;
  rows: number;
  pid: number | null;
  cwdFallback: boolean;
}

interface SessionView extends TerminalSessionInfo {
  exited: boolean;
}

interface OutputPayload {
  sessionId: string;
  data: string;
}

interface ExitPayload {
  sessionId: string;
}

interface TerminalPanelProps {
  /** Whether the panel body is expanded. Collapsing keeps sessions alive. */
  open: boolean;
  /** Current workspace directory; used as the default shell working directory. */
  cwd: string;
  onToggleCollapse: () => void;
}

interface TerminalHandle {
  term: Terminal;
  fit: FitAddon;
}

const THEME = {
  background: "#0d0e12",
  foreground: "#d6d8df",
  cursor: "#7bd88f",
  selectionBackground: "#2b3040",
  black: "#111318",
  red: "#e06c75",
  green: "#7bd88f",
  yellow: "#e5c07b",
  blue: "#61afef",
  magenta: "#c678dd",
  cyan: "#56b6c2",
  white: "#d6d8df",
};

function ipcMessage(err: unknown): string {
  if (typeof err === "object" && err !== null && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

function shellLabel(shell: string): string {
  return shell.split("/").filter(Boolean).pop() ?? shell;
}

/**
 * Integrated terminal panel. Each tab is a live PTY-backed shell session.
 *
 * Nothing runs automatically: a session is only created when the user clicks
 * "Start shell" / "New shell", and the backend spawns the plain login shell with no
 * arguments and no elevated privileges. Closing a tab kills its child process.
 */
export function TerminalPanel({ open, cwd, onToggleCollapse }: TerminalPanelProps) {
  const inTauri = isTauri();
  const [sessions, setSessions] = useState<SessionView[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handlesRef = useRef<Map<string, TerminalHandle>>(new Map());
  const hostsRef = useRef<Map<string, HTMLDivElement>>(new Map());
  const sessionsRef = useRef<SessionView[]>([]);
  sessionsRef.current = sessions;

  const activeSession = sessions.find((s) => s.id === activeId) ?? null;

  const registerHost = useCallback(
    (id: string) => (el: HTMLDivElement | null) => {
      if (el) hostsRef.current.set(id, el);
      else hostsRef.current.delete(id);
    },
    [],
  );

  /**
   * Creates the xterm instance for a session once its container is mounted.
   *
   * This also runs while the panel is collapsed: the container stays mounted
   * (hidden with CSS) so collapsing and expanding never destroys the terminal
   * or drops output that arrives in between.
   */
  useEffect(() => {
    for (const session of sessions) {
      if (handlesRef.current.has(session.id)) continue;
      const host = hostsRef.current.get(session.id);
      if (!host) continue;

      const term = new Terminal({
        convertEol: false,
        cursorBlink: true,
        fontFamily: '"JetBrains Mono", "Fira Code", monospace',
        fontSize: 12,
        lineHeight: 1.2,
        scrollback: 5000,
        theme: THEME,
      });
      const fit = new FitAddon();
      term.loadAddon(fit);
      term.open(host);
      try {
        fit.fit();
      } catch {
        // Container can be zero-sized while collapsed; the resize effect retries.
      }

      term.onData((data) => {
        void invoke("write_terminal", { sessionId: session.id, data }).catch((err) => {
          setError(ipcMessage(err));
        });
      });

      handlesRef.current.set(session.id, { term, fit });
      void invoke("resize_terminal", {
        sessionId: session.id,
        cols: term.cols,
        rows: term.rows,
      }).catch(() => {});
    }
    // `open` participates so expanding retries the initial fit calculation.
  }, [sessions, open]);

  /** Streams PTY output into the matching terminal, and marks exited sessions. */
  useEffect(() => {
    if (!inTauri) return;
    let cancelled = false;
    let unlistenOutput: UnlistenFn | undefined;
    let unlistenExit: UnlistenFn | undefined;

    void (async () => {
      unlistenOutput = await listen<OutputPayload>("terminal://output", (event) => {
        const { sessionId, data } = event.payload;
        handlesRef.current.get(sessionId)?.term.write(data);
      });
      unlistenExit = await listen<ExitPayload>("terminal://exit", (event) => {
        const { sessionId } = event.payload;
        handlesRef.current.get(sessionId)?.term.write("\r\n[process exited]\r\n");
        setSessions((prev) =>
          prev.map((s) => (s.id === sessionId ? { ...s, exited: true } : s)),
        );
      });
      if (cancelled) {
        unlistenOutput?.();
        unlistenExit?.();
      }
    })();

    return () => {
      cancelled = true;
      unlistenOutput?.();
      unlistenExit?.();
    };
  }, [inTauri]);

  /** Keeps the active PTY sized to its container. */
  useEffect(() => {
    if (!open || !activeId) return;
    const host = hostsRef.current.get(activeId);
    const container = host?.parentElement ?? null;
    if (!container) return;

    let frame = 0;
    const fitActive = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const handle = handlesRef.current.get(activeId);
        if (!handle) return;
        try {
          handle.fit.fit();
        } catch {
          return;
        }
        void invoke("resize_terminal", {
          sessionId: activeId,
          cols: handle.term.cols,
          rows: handle.term.rows,
        }).catch(() => {});
      });
    };

    const observer = new ResizeObserver(fitActive);
    observer.observe(container);
    fitActive();

    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, [open, activeId, sessions.length]);

  /** Focuses the active terminal when switching tabs. */
  useEffect(() => {
    if (!open || !activeId) return;
    handlesRef.current.get(activeId)?.term.focus();
  }, [open, activeId]);

  const startSession = useCallback(async () => {
    if (!inTauri) {
      setError("The terminal requires the SysDeck desktop app (PTY backend unavailable).");
      return;
    }
    setStarting(true);
    setError(null);
    try {
      const info = await invoke<TerminalSessionInfo>("create_terminal_session", {
        cwd: cwd || null,
        cols: 100,
        rows: 24,
      });
      setSessions((prev) => [...prev, { ...info, exited: false }]);
      setActiveId(info.id);
    } catch (err) {
      setError(ipcMessage(err));
    } finally {
      setStarting(false);
    }
  }, [inTauri, cwd]);

  const closeSession = useCallback(
    (sessionId: string) => {
      const handle = handlesRef.current.get(sessionId);
      handle?.term.dispose();
      handlesRef.current.delete(sessionId);
      hostsRef.current.delete(sessionId);

      const remaining = sessions.filter((s) => s.id !== sessionId);
      setSessions(remaining);
      setActiveId((current) =>
        current === sessionId
          ? (remaining[remaining.length - 1]?.id ?? null)
          : current,
      );

      if (inTauri) {
        void invoke("close_terminal", { sessionId }).catch(() => {});
      }
    },
    [inTauri, sessions],
  );

  /** On unmount, dispose terminals and ask the backend to kill every child. */
  useEffect(() => {
    const handles = handlesRef.current;
    return () => {
      for (const session of sessionsRef.current) {
        void invoke("close_terminal", { sessionId: session.id }).catch(() => {});
      }
      for (const handle of handles.values()) {
        handle.term.dispose();
      }
      handles.clear();
    };
  }, []);

  return (
    <div className="terminal-shell">
      <div className="terminal-header">
        <div className="terminal-title">
          <span>Terminal</span>
          {activeSession && (
            <span className="tree-tag" title={activeSession.cwd}>
              {shellLabel(activeSession.shell)}
            </span>
          )}
        </div>

        <div className="terminal-tabs" role="tablist" aria-label="Terminal sessions">
          {sessions.map((session) => (
            <div
              key={session.id}
              className={`terminal-tab ${session.id === activeId ? "active" : ""} ${
                session.exited ? "exited" : ""
              }`}
            >
              <button
                type="button"
                role="tab"
                aria-selected={session.id === activeId}
                className="terminal-tab-label"
                onClick={() => setActiveId(session.id)}
                title={`${session.shell} in ${session.cwd}`}
              >
                {shellLabel(session.shell)}
                {session.exited ? " (exited)" : ""}
              </button>
              <button
                type="button"
                className="terminal-tab-close"
                aria-label={`Close terminal ${shellLabel(session.shell)}`}
                onClick={() => closeSession(session.id)}
              >
                ×
              </button>
            </div>
          ))}
        </div>

        <div className="terminal-actions">
          <button
            type="button"
            className="mini-btn"
            onClick={() => void startSession()}
            disabled={starting || !inTauri}
            title={inTauri ? "Open a new shell session" : "Requires the desktop app"}
          >
            {starting ? "Starting…" : sessions.length === 0 ? "Start shell" : "New shell"}
          </button>
          <button type="button" className="icon-btn" onClick={onToggleCollapse}>
            {open ? "Collapse" : "Expand"}
          </button>
        </div>
      </div>

      <div className="terminal-body terminal-body-live">
          {error && (
            <div className="terminal-error" role="alert">
              <span>{error}</span>
              <button
                type="button"
                className="mini-btn"
                onClick={() => setError(null)}
                aria-label="Dismiss terminal error"
              >
                Dismiss
              </button>
            </div>
          )}

          {sessions.length === 0 ? (
            <div className="terminal-empty">
              <p>No shell session is running.</p>
              <p className="terminal-hint">
                Sessions start only when you click “Start shell”. No command is executed
                automatically, and nothing is elevated.
              </p>
            </div>
          ) : (
            <div className="terminal-views">
              {sessions.map((session) => (
                <div
                  key={session.id}
                  className="terminal-view"
                  style={{ display: session.id === activeId ? "block" : "none" }}
                >
                  <div className="terminal-xterm" ref={registerHost(session.id)} />
                </div>
              ))}
            </div>
          )}

          {activeSession && (
            <div className="terminal-footer">
              <span>{activeSession.cwd}</span>
              {activeSession.cwdFallback && (
                <span className="terminal-warn">workspace dir unavailable — used $HOME</span>
              )}
              <span>
                {activeSession.cols}×{activeSession.rows}
              </span>
              {activeSession.pid !== null && <span>pid {activeSession.pid}</span>}
            </div>
          )}
        </div>

    </div>
  );
}
