//! Integrated PTY terminal backend.
//!
//! Owns interactive shell sessions spawned through `portable-pty`, streams their output to the
//! frontend as Tauri events, and handles resize/close/cleanup. Nothing here executes a command on
//! the user's behalf: a session is exactly the user's `$SHELL` (or a fallback) started in a
//! working directory, with no arguments and no privilege escalation.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;

use app_core::AppError;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// Event emitted with `{ sessionId, data }` for each chunk of terminal output.
pub const OUTPUT_EVENT: &str = "terminal://output";
/// Event emitted with `{ sessionId }` when the shell process exits or the PTY closes.
pub const EXIT_EVENT: &str = "terminal://exit";

const MIN_COLS: u16 = 20;
const MAX_COLS: u16 = 500;
const MIN_ROWS: u16 = 5;
const MAX_ROWS: u16 = 200;
const READ_CHUNK_BYTES: usize = 8192;

/// Metadata describing a live terminal session, returned to the frontend after creation.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSessionInfo {
    pub id: String,
    pub shell: String,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    pub pid: Option<u32>,
    /// True when the requested working directory was unusable and `HOME`/`/` was used instead.
    pub cwd_fallback: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TerminalOutput {
    session_id: String,
    data: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TerminalExit {
    session_id: String,
}

/// Picks the user's shell, falling back to a shell that actually exists on this system.
pub fn resolve_shell(user_shell: Option<&str>) -> String {
    if let Some(candidate) = user_shell {
        let path = Path::new(candidate);
        if path.is_absolute() && path.is_file() {
            return candidate.to_string();
        }
    }
    for fallback in ["/bin/bash", "/bin/sh", "/usr/bin/bash"] {
        if Path::new(fallback).is_file() {
            return fallback.to_string();
        }
    }
    "sh".to_string()
}

/// Resolves the starting directory for a session. Returns the path and whether a fallback was used.
pub fn resolve_cwd(requested: Option<&str>) -> (PathBuf, bool) {
    if let Some(raw) = requested {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            if path.is_dir() {
                return (path, false);
            }
        }
    }

    let had_request = requested.is_some_and(|value| !value.trim().is_empty());
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        if home.is_dir() {
            return (home, had_request);
        }
    }
    (PathBuf::from("/"), had_request)
}

/// Clamps requested dimensions into a sane PTY size so a bad resize cannot break the session.
pub fn sanitize_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.clamp(MIN_ROWS, MAX_ROWS),
        cols: cols.clamp(MIN_COLS, MAX_COLS),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Decodes a byte stream into UTF-8 text without corrupting characters split across reads.
#[derive(Default)]
pub struct Utf8StreamDecoder {
    pending: Vec<u8>,
}

impl Utf8StreamDecoder {
    /// Feeds a chunk and returns whatever complete text is now available.
    pub fn push(&mut self, bytes: &[u8]) -> String {
        let mut buffer = std::mem::take(&mut self.pending);
        buffer.extend_from_slice(bytes);

        match std::str::from_utf8(&buffer) {
            Ok(text) => {
                self.pending.clear();
                text.to_string()
            }
            Err(err) => {
                let valid_up_to = err.valid_up_to();
                let mut output = String::from_utf8_lossy(&buffer[..valid_up_to]).into_owned();
                if err.error_len().is_some() {
                    // Invalid bytes: replace them rather than stalling the stream.
                    output.push_str(&String::from_utf8_lossy(&buffer[valid_up_to..]));
                    self.pending.clear();
                } else {
                    // Incomplete trailing character: keep it for the next chunk.
                    self.pending = buffer[valid_up_to..].to_vec();
                }
                output
            }
        }
    }

    /// Returns any buffered bytes at end-of-stream, replacing an incomplete tail.
    pub fn flush(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let text = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        text
    }
}

/// Everything needed to start one interactive shell.
#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub shell: String,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
}

impl SpawnSpec {
    pub fn new(shell: impl Into<String>, cwd: impl Into<PathBuf>, cols: u16, rows: u16) -> Self {
        Self {
            shell: shell.into(),
            cwd: cwd.into(),
            cols,
            rows,
        }
    }
}

/// A single live PTY-backed shell session.
pub struct PtySession {
    pub info: TerminalSessionInfo,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}

impl PtySession {
    /// Spawns the shell with no arguments. `on_output` receives decoded text, `on_exit` fires once
    /// when the child exits or the PTY reaches EOF.
    pub fn spawn<F, G>(id: String, spec: SpawnSpec, mut on_output: F, on_exit: G) -> Result<Self, AppError>
    where
        F: FnMut(String) + Send + 'static,
        G: FnOnce() + Send + 'static,
    {
        if spec.shell.trim().is_empty() {
            return Err(AppError::InvalidInput("shell must not be empty".to_string()));
        }
        if !spec.cwd.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "working directory does not exist: {}",
                spec.cwd.display()
            )));
        }

        let size = sanitize_size(spec.cols, spec.rows);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(size)
            .map_err(|err| AppError::Integration(format!("failed to open PTY: {err}")))?;

        let mut command = CommandBuilder::new(&spec.shell);
        command.cwd(&spec.cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");

        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|err| AppError::Integration(format!("failed to spawn shell: {err}")))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|err| AppError::Integration(format!("failed to read PTY: {err}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|err| AppError::Integration(format!("failed to write PTY: {err}")))?;

        let pid = child.process_id();
        let info = TerminalSessionInfo {
            id,
            shell: spec.shell.clone(),
            cwd: spec.cwd.display().to_string(),
            cols: size.cols,
            rows: size.rows,
            pid,
            cwd_fallback: false,
        };

        thread::Builder::new()
            .name(format!("pty-read-{}", info.id))
            .spawn(move || {
                let mut decoder = Utf8StreamDecoder::default();
                let mut buffer = [0u8; READ_CHUNK_BYTES];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(n) => {
                            let text = decoder.push(&buffer[..n]);
                            if !text.is_empty() {
                                on_output(text);
                            }
                        }
                        Err(_) => break,
                    }
                }
                let tail = decoder.flush();
                if !tail.is_empty() {
                    on_output(tail);
                }
                on_exit();
            })
            .map_err(|err| AppError::Integration(format!("failed to start PTY reader: {err}")))?;

        Ok(Self {
            info,
            master: pair.master,
            writer,
            child,
        })
    }

    /// Sends keystrokes/bytes to the shell. Never used to run anything implicitly.
    pub fn write(&mut self, data: &str) -> Result<(), AppError> {
        if data.is_empty() {
            return Ok(());
        }
        self.writer
            .write_all(data.as_bytes())
            .and_then(|_| self.writer.flush())
            .map_err(AppError::Io)
    }

    /// Resizes the PTY, clamped to a sane range.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), AppError> {
        let size = sanitize_size(cols, rows);
        self.master
            .resize(size)
            .map_err(|err| AppError::Integration(format!("failed to resize PTY: {err}")))?;
        self.info.cols = size.cols;
        self.info.rows = size.rows;
        Ok(())
    }

    /// Kills the child process and closes the session.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.process_id()
    }
}

/// Registry of live terminal sessions owned by the Tauri app.
#[derive(Default)]
pub struct TerminalManager {
    sessions: Mutex<HashMap<String, PtySession>>,
    next_id: AtomicU64,
}

impl TerminalManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a shell session for `cwd` (or `HOME`) and begins streaming output to the frontend.
    pub fn create(
        &self,
        app: &AppHandle,
        cwd: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Result<TerminalSessionInfo, AppError> {
        let shell = resolve_shell(std::env::var("SHELL").ok().as_deref());
        let (resolved_cwd, cwd_fallback) = resolve_cwd(cwd.as_deref());
        let id = format!("term-{}", self.next_id.fetch_add(1, Ordering::Relaxed));

        let output_app = app.clone();
        let output_id = id.clone();
        let exit_app = app.clone();
        let exit_id = id.clone();

        let mut session = PtySession::spawn(
            id.clone(),
            SpawnSpec::new(shell, resolved_cwd, cols, rows),
            move |data| {
                let _ = output_app.emit(
                    OUTPUT_EVENT,
                    TerminalOutput {
                        session_id: output_id.clone(),
                        data,
                    },
                );
            },
            move || {
                let _ = exit_app.emit(
                    EXIT_EVENT,
                    TerminalExit {
                        session_id: exit_id.clone(),
                    },
                );
            },
        )?;

        session.info.cwd_fallback = cwd_fallback;

        let info = session.info.clone();
        let mut sessions = self.lock();
        sessions.insert(id, session);
        Ok(info)
    }

    pub fn write(&self, session_id: &str, data: &str) -> Result<(), AppError> {
        let mut sessions = self.lock();
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| AppError::NotFound(format!("terminal session {session_id}")))?;
        session.write(data)
    }

    pub fn resize(&self, session_id: &str, cols: u16, rows: u16) -> Result<(), AppError> {
        let mut sessions = self.lock();
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| AppError::NotFound(format!("terminal session {session_id}")))?;
        session.resize(cols, rows)
    }

    /// Closes a session: kills the child, drops the PTY, and removes it from the registry.
    pub fn close(&self, session_id: &str) -> Result<(), AppError> {
        let removed = self.lock().remove(session_id);
        match removed {
            Some(mut session) => {
                session.kill();
                Ok(())
            }
            None => Err(AppError::NotFound(format!(
                "terminal session {session_id}"
            ))),
        }
    }

    /// Kills every live session. Called on app exit so no shells outlive the window.
    pub fn kill_all(&self) {
        let mut sessions = self.lock();
        for (_, mut session) in sessions.drain() {
            session.kill();
        }
    }

    pub fn session_count(&self) -> usize {
        self.lock().len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PtySession>> {
        self.sessions.lock().unwrap_or_else(|err| err.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::{Duration, Instant};

    fn temp_dir(label: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "sysdeck-terminal-{label}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shell() -> String {
        resolve_shell(Some("/bin/sh"))
    }

    #[test]
    fn resolve_shell_uses_existing_user_shell_and_falls_back() {
        assert_eq!(resolve_shell(Some("/bin/sh")), "/bin/sh");
        let fallback = resolve_shell(Some("/nonexistent/shell"));
        assert!(Path::new(&fallback).is_file(), "fallback shell must exist");
        assert_ne!(fallback, "/nonexistent/shell");
    }

    #[test]
    fn resolve_cwd_uses_requested_directory_and_flags_fallbacks() {
        let dir = temp_dir("cwd");
        let (resolved, fallback) = resolve_cwd(Some(dir.to_str().unwrap()));
        assert_eq!(resolved, dir);
        assert!(!fallback);

        let (fallback_dir, fell_back) = resolve_cwd(Some("/definitely/not/a/dir"));
        assert!(fell_back);
        assert!(fallback_dir.is_dir(), "fallback must be an existing dir");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clamps_requested_pty_dimensions() {
        let tiny = sanitize_size(1, 1);
        assert_eq!(tiny.cols, MIN_COLS);
        assert_eq!(tiny.rows, MIN_ROWS);

        let huge = sanitize_size(u16::MAX, u16::MAX);
        assert_eq!(huge.cols, MAX_COLS);
        assert_eq!(huge.rows, MAX_ROWS);

        let normal = sanitize_size(100, 40);
        assert_eq!((normal.cols, normal.rows), (100, 40));
    }

    #[test]
    fn utf8_decoder_preserves_split_multibyte_and_flags_invalid_bytes() {
        let mut decoder = Utf8StreamDecoder::default();
        // "é" split across two reads must not become a replacement character.
        assert_eq!(decoder.push(&[0x63, 0x61, 0x66, 0xC3]), "caf");
        assert_eq!(decoder.push(&[0xA9]), "é");

        let mut invalid = Utf8StreamDecoder::default();
        let text = invalid.push(&[0xFF, 0x41]);
        assert!(text.contains('\u{FFFD}'));
        assert!(text.contains('A'));
    }

    #[test]
    fn utf8_decoder_flushes_an_incomplete_tail_at_end_of_stream() {
        let mut decoder = Utf8StreamDecoder::default();
        // A multibyte character cut off by end-of-stream is replaced, not lost
        // silently and not carried past the session's last chunk.
        assert_eq!(decoder.push(&[0x61, 0xC3]), "a");
        assert_eq!(decoder.flush(), "\u{FFFD}");
        assert_eq!(decoder.flush(), "", "flush must be idempotent once empty");
    }

    fn read_until(
        rx: &std::sync::mpsc::Receiver<String>,
        needle: &str,
        timeout: Duration,
    ) -> String {
        let deadline = Instant::now() + timeout;
        let mut collected = String::new();
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(chunk) => {
                    collected.push_str(&chunk);
                    if collected.contains(needle) {
                        return collected;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        collected
    }

    #[test]
    fn shell_session_echoes_resizes_and_closes_cleanly() {
        let dir = temp_dir("echo");
        let (tx, rx) = channel();
        let (exit_tx, exit_rx) = channel();

        let mut session = PtySession::spawn(
            "test-1".to_string(),
            SpawnSpec::new(shell(), &dir, 80, 24),
            move |text| {
                let _ = tx.send(text);
            },
            move || {
                let _ = exit_tx.send(());
            },
        )
        .expect("shell session should spawn");

        session
            .write("echo SYSDECK_PTY_OK\n")
            .expect("writing to the shell should succeed");

        let output = read_until(&rx, "SYSDECK_PTY_OK", Duration::from_secs(10));
        assert!(
            output.contains("SYSDECK_PTY_OK"),
            "shell did not echo marker: {output:?}"
        );

        session.resize(120, 40).expect("resize should succeed");
        assert_eq!(session.info.cols, 120);
        assert_eq!(session.info.rows, 40);

        session.kill();
        assert!(
            exit_rx.recv_timeout(Duration::from_secs(10)).is_ok(),
            "reader should observe the session exit"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multiple_sessions_are_independent() {
        let dir_a = temp_dir("multi-a");
        let dir_b = temp_dir("multi-b");
        let (tx_a, rx_a) = channel();
        let (tx_b, rx_b) = channel();

        let mut session_a = PtySession::spawn(
            "test-a".to_string(),
            SpawnSpec::new(shell(), &dir_a, 80, 24),
            move |text| {
                let _ = tx_a.send(text);
            },
            || {},
        )
        .expect("first session should spawn");

        let mut session_b = PtySession::spawn(
            "test-b".to_string(),
            SpawnSpec::new(shell(), &dir_b, 100, 30),
            move |text| {
                let _ = tx_b.send(text);
            },
            || {},
        )
        .expect("second session should spawn");

        session_a.write("echo SESSION_A\n").unwrap();
        session_b.write("echo SESSION_B\n").unwrap();

        let out_a = read_until(&rx_a, "SESSION_A", Duration::from_secs(10));
        let out_b = read_until(&rx_b, "SESSION_B", Duration::from_secs(10));

        assert!(out_a.contains("SESSION_A"), "session A output: {out_a:?}");
        assert!(out_b.contains("SESSION_B"), "session B output: {out_b:?}");
        assert!(
            !out_a.contains("SESSION_B"),
            "sessions must not share output streams"
        );
        assert_ne!(session_a.pid(), session_b.pid());

        session_a.kill();
        session_b.kill();

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    fn insert_session(manager: &TerminalManager, id: &str) -> std::sync::mpsc::Receiver<()> {
        let dir = temp_dir(id);
        let (exit_tx, exit_rx) = channel();
        let session = PtySession::spawn(
            id.to_string(),
            SpawnSpec::new(shell(), &dir, 80, 24),
            |_| {},
            move || {
                let _ = exit_tx.send(());
            },
        )
        .expect("session should spawn");
        manager.lock().insert(id.to_string(), session);
        exit_rx
    }

    #[test]
    fn close_kills_the_child_and_forgets_the_session() {
        let manager = TerminalManager::new();
        let exit_rx = insert_session(&manager, "close-me");
        assert_eq!(manager.session_count(), 1);

        manager.close("close-me").expect("close should succeed");
        assert_eq!(manager.session_count(), 0);
        assert!(
            exit_rx.recv_timeout(Duration::from_secs(10)).is_ok(),
            "child process should exit when the session is closed"
        );

        let err = manager
            .close("close-me")
            .expect_err("closing twice must fail");
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn kill_all_terminates_every_session() {
        let manager = TerminalManager::new();
        let exits = [
            insert_session(&manager, "all-a"),
            insert_session(&manager, "all-b"),
            insert_session(&manager, "all-c"),
        ];
        assert_eq!(manager.session_count(), 3);

        manager.kill_all();
        assert_eq!(manager.session_count(), 0);
        for (index, rx) in exits.iter().enumerate() {
            assert!(
                rx.recv_timeout(Duration::from_secs(10)).is_ok(),
                "session {index} should have been killed"
            );
        }
    }

    #[test]
    fn writing_to_an_unknown_session_is_rejected() {
        let manager = TerminalManager::new();
        assert!(matches!(
            manager.write("nope", "ls\n"),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            manager.resize("nope", 80, 24),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn spawning_in_missing_directory_is_rejected() {
        let err = match PtySession::spawn(
            "bad".to_string(),
            SpawnSpec::new(shell(), "/definitely/not/a/dir", 80, 24),
            |_| {},
            || {},
        ) {
            Ok(_) => panic!("missing cwd must be rejected"),
            Err(err) => err,
        };
        assert!(matches!(err, AppError::InvalidInput(_)));
    }
}
