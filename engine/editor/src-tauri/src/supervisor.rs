//! Runtime process supervisor for the headless/editor `engine_runtime` child host.

use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader, Read, Write},
    mem,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::project::{ProjectSummary, discover_engine_root, load_project_manifest_only};

const MAX_LOG_ENTRIES: usize = 500;
const MAX_RECENT_STDERR_LINES: usize = 24;
const STDERR_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
const PREFERRED_BRP_PORT: u16 = 15702;
const PREFERRED_IPC_PORT: u16 = 15704;
const READY_TIMEOUT: Duration = Duration::from_secs(25);
const READY_WAIT_SLICE: Duration = Duration::from_millis(15);
const FALLBACK_PROBE_INITIAL: Duration = Duration::from_millis(25);
const FALLBACK_PROBE_MAX: Duration = Duration::from_millis(50);
const BRP_CONNECT_TIMEOUT: Duration = Duration::from_millis(50);
const BRP_IO_TIMEOUT: Duration = Duration::from_millis(150);
const MIN_VIEWPORT_DIMENSION: u32 = 64;
const READY_SENTINEL_PREFIX: &str = "[BV9_READY]";
const LOG_BATCH_MAX_SIZE: usize = 32;
const LOG_BATCH_FLUSH_INTERVAL: Duration = Duration::from_millis(40);

/// Lifecycle state of the managed `engine_runtime` host process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineHostState {
    /// No runtime host is running.
    Stopped,
    /// The runtime host is building or booting and waiting for BRP readiness.
    Starting,
    /// The runtime host is running and accepting BRP and IPC connections.
    Running,
    /// The runtime host exited unexpectedly or failed to start.
    Crashed,
}

/// Current status snapshot of the supervised `engine_runtime` host process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineHostStatus {
    /// Current lifecycle state.
    pub state: EngineHostState,
    /// Canonical project directory for the active or last-launched host.
    pub project_dir: Option<String>,
    /// Display name of the active or last-launched project.
    pub project_name: Option<String>,
    /// HTTP URL for the Bevy Remote Protocol endpoint.
    pub brp_url: Option<String>,
    /// WebSocket URL for the viewport/frame IPC endpoint.
    pub ipc_url: Option<String>,
    /// Bound local TCP port for BRP.
    pub brp_port: Option<u16>,
    /// Bound local TCP port for viewport IPC.
    pub ipc_port: Option<u16>,
    /// OS process identifier of the running `engine_runtime` child.
    pub pid: Option<u32>,
    /// Human-readable error message from the most recent startup failure or crash.
    pub last_error: Option<String>,
}

impl Default for EngineHostStatus {
    fn default() -> Self {
        Self {
            state: EngineHostState::Stopped,
            project_dir: None,
            project_name: None,
            brp_url: None,
            ipc_url: None,
            brp_port: None,
            ipc_port: None,
            pid: None,
            last_error: None,
        }
    }
}

/// Structured log entry captured from the supervisor, Cargo, or `engine_runtime`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineLogMessage {
    /// Unix epoch timestamp in milliseconds when the log line was recorded.
    pub timestamp_ms: u64,
    /// Normalized severity level (`"trace"`, `"debug"`, `"info"`, `"warn"`, `"error"`).
    pub level: String,
    /// Logical source target (e.g., `"supervisor"`, `"cargo"`, `"engine_runtime"`).
    pub target: String,
    /// Log message text with ANSI escapes stripped.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VerifiedBuildCache {
    bin_path: PathBuf,
    source_mtime: SystemTime,
    bin_mtime: SystemTime,
    bin_size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VerifiedBuildStamp {
    source_mtime_nanos: u128,
    bin_mtime_nanos: u128,
    bin_size: u64,
}

#[derive(Debug, Default)]
struct LogBatchBuffer {
    pending: Vec<EngineLogMessage>,
    first_pending_at: Option<Instant>,
}

impl LogBatchBuffer {
    fn push(
        &mut self,
        entry: EngineLogMessage,
        now: Instant,
        flush_immediately: bool,
    ) -> Option<Vec<EngineLogMessage>> {
        let is_error = entry.level == "error";
        if self.pending.is_empty() {
            self.first_pending_at = Some(now);
        }
        self.pending.push(entry);
        let elapsed_ready = self.first_pending_at.is_some_and(|first| {
            now.saturating_duration_since(first) >= LOG_BATCH_FLUSH_INTERVAL
        });
        if flush_immediately || is_error || self.pending.len() >= LOG_BATCH_MAX_SIZE || elapsed_ready
        {
            self.take()
        } else {
            None
        }
    }

    fn take(&mut self) -> Option<Vec<EngineLogMessage>> {
        if self.pending.is_empty() {
            return None;
        }
        self.first_pending_at = None;
        Some(mem::take(&mut self.pending))
    }

    fn take_if_due(&mut self, now: Instant) -> Option<Vec<EngineLogMessage>> {
        let due = self.first_pending_at.is_some_and(|first| {
            now.saturating_duration_since(first) >= LOG_BATCH_FLUSH_INTERVAL
        });
        if due { self.take() } else { None }
    }

    fn time_until_due(&self, now: Instant) -> Option<Duration> {
        let first = self.first_pending_at?;
        let deadline = first + LOG_BATCH_FLUSH_INTERVAL;
        Some(deadline.saturating_duration_since(now))
    }

    fn clear(&mut self) {
        self.pending.clear();
        self.first_pending_at = None;
    }
}

enum StreamLineAction {
    Stop,
    Continue,
    Emit(Vec<EngineLogMessage>),
    SpawnFlusher,
}

struct SupervisorInner {
    generation: u64,
    status: EngineHostStatus,
    child: Option<Child>,
    logs: VecDeque<EngineLogMessage>,
    recent_stderr: VecDeque<String>,
    verified_build: Option<VerifiedBuildCache>,
    log_batch: LogBatchBuffer,
    flusher_running: bool,
    last_viewport: (Option<u32>, Option<u32>),
}

impl Default for SupervisorInner {
    fn default() -> Self {
        Self {
            generation: 0,
            status: EngineHostStatus::default(),
            child: None,
            logs: VecDeque::with_capacity(MAX_LOG_ENTRIES),
            recent_stderr: VecDeque::with_capacity(MAX_RECENT_STDERR_LINES),
            verified_build: None,
            log_batch: LogBatchBuffer::default(),
            flusher_running: false,
            last_viewport: (None, None),
        }
    }
}

/// Thread-safe handle managing the lifecycle, logs, and readiness of the `engine_runtime` process.
#[derive(Clone)]
pub struct EngineSupervisor {
    inner: Arc<Mutex<SupervisorInner>>,
}

impl Default for EngineSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for EngineSupervisor {
    fn drop(&mut self) {
        if Arc::strong_count(&self.inner) == 1 {
            let _ = self.stop_internal(None);
        }
    }
}

impl EngineSupervisor {
    /// Creates a new supervisor in the [`EngineHostState::Stopped`] state.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(SupervisorInner::default())),
        }
    }

    /// Returns the latest [`EngineHostStatus`] snapshot.
    pub fn status(&self) -> EngineHostStatus {
        self.inner
            .lock()
            .map(|guard| guard.status.clone())
            .unwrap_or_default()
    }

    /// Returns a copy of the bounded in-memory log history.
    pub fn recent_logs(&self) -> Vec<EngineLogMessage> {
        self.inner
            .lock()
            .map(|guard| guard.logs.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Clears the in-memory log buffer and any pending unemitted log batch.
    pub fn clear_logs(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.logs.clear();
            guard.log_batch.clear();
        }
    }

    /// Pre-warms engine workspace discovery, OS filesystem caches, and verified-build metadata
    /// while the user is on the Project Hub without launching a build or interfering with an
    /// active `start()`.
    pub fn prewarm_binary(&self) {
        let Some(engine_root) = discover_engine_root() else {
            return;
        };

        if let Some(explicit) = std::env::var_os("BEVY9_RUNTIME_BIN") {
            let _ = fs::metadata(PathBuf::from(explicit));
            return;
        }

        let bin_name = runtime_binary_name();
        if let Some(sibling) = sibling_runtime_binary(bin_name) {
            let _ = fs::metadata(sibling);
            return;
        }

        // Do not contend with or duplicate work for a user-initiated startup.
        if self.current_generation() != 0 {
            return;
        }

        let prefer_release = !cfg!(debug_assertions);
        let debug_bin = engine_root.join("target/debug").join(bin_name);
        let release_bin = engine_root.join("target/release").join(bin_name);
        let (preferred_bin, preferred_is_release, fallback_bin, fallback_is_release) =
            if prefer_release {
                (&release_bin, true, &debug_bin, false)
            } else {
                (&debug_bin, false, &release_bin, true)
            };

        let newest_source_mtime = latest_runtime_source_mtime(&engine_root);

        if self.current_generation() != 0 {
            return;
        }

        if !is_workspace_binary_fresh(
            self,
            &engine_root,
            preferred_bin,
            preferred_is_release,
            newest_source_mtime,
        ) {
            let _ = is_workspace_binary_fresh(
                self,
                &engine_root,
                fallback_bin,
                fallback_is_release,
                newest_source_mtime,
            );
        }
    }

    /// Stops the active runtime host process if running and emits updated status to the UI.
    pub fn stop(&self, app: &AppHandle) -> EngineHostStatus {
        self.stop_internal(Some(app))
    }

    /// Restarts the active runtime host for the currently selected project, preserving viewport size.
    pub fn restart(&self, app: &AppHandle) -> Result<EngineHostStatus, String> {
        let (project_dir, viewport) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| "supervisor state poisoned".to_owned())?;
            let dir = guard.status.project_dir.clone().ok_or_else(|| {
                "Cannot restart Engine Host: no active project selected".to_owned()
            })?;
            (dir, guard.last_viewport)
        };
        self.start_with_viewport(app, &project_dir, viewport.0, viewport.1)
    }

    /// Starts the runtime host for `project_path` using default viewport dimensions.
    pub fn start(&self, app: &AppHandle, project_path: &str) -> Result<EngineHostStatus, String> {
        self.start_with_viewport(app, project_path, None, None)
    }

    /// Starts the runtime host for `project_path` with optional initial viewport dimensions.
    pub fn start_with_viewport(
        &self,
        app: &AppHandle,
        project_path: &str,
        viewport_width: Option<u32>,
        viewport_height: Option<u32>,
    ) -> Result<EngineHostStatus, String> {
        let summary =
            load_project_manifest_only(Path::new(project_path)).map_err(|err| format!("{err:#}"))?;
        self.start_with_summary(app, summary, viewport_width, viewport_height)
    }

    pub(crate) fn start_with_summary(
        &self,
        app: &AppHandle,
        summary: ProjectSummary,
        viewport_width: Option<u32>,
        viewport_height: Option<u32>,
    ) -> Result<EngineHostStatus, String> {
        let (my_gen, previous_child, prev_brp_port, prev_ipc_port) = {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| "supervisor state poisoned".to_owned())?;
            guard.generation = guard.generation.wrapping_add(1);
            let my_gen = guard.generation;
            let previous_child = guard.child.take();
            let prev_brp = guard.status.brp_port;
            let prev_ipc = guard.status.ipc_port;
            guard.recent_stderr.clear();
            guard.last_viewport = (viewport_width, viewport_height);
            guard.status = EngineHostStatus {
                state: EngineHostState::Starting,
                project_dir: Some(summary.root_dir.clone()),
                project_name: Some(summary.name.clone()),
                brp_url: None,
                ipc_url: None,
                brp_port: None,
                ipc_port: None,
                pid: None,
                last_error: None,
            };
            (my_gen, previous_child, prev_brp, prev_ipc)
        };

        // Reap the previous child asynchronously so startup proceeds immediately on fresh ports.
        if let Some(child) = previous_child {
            spawn_child_reaper(child);
        }

        self.emit_status(app);
        self.push_log_with_flush(
            Some(app),
            "info",
            "supervisor",
            format!("Starting Engine Host for project '{}'...", summary.name),
            true,
        );

        let engine_root = discover_engine_root();
        let runtime_bin = match resolve_or_build_runtime_binary(
            self,
            app,
            engine_root.as_deref(),
            Path::new(&summary.root_dir),
            my_gen,
        ) {
            Ok(bin) => bin,
            Err(err) => {
                self.mark_failed(Some(app), my_gen, err.clone());
                return Err(err);
            }
        };

        if !self.is_generation(my_gen) {
            return Err("Engine Host startup was superseded".to_owned());
        }

        let mut avoid_ports = Vec::with_capacity(3);
        if let Some(old_brp) = prev_brp_port {
            avoid_ports.push(old_brp);
        }
        if let Some(old_ipc) = prev_ipc_port {
            avoid_ports.push(old_ipc);
        }
        let brp_port = allocate_port_avoiding(PREFERRED_BRP_PORT, &avoid_ports);
        avoid_ports.push(brp_port);
        let ipc_port = allocate_port_avoiding(PREFERRED_IPC_PORT, &avoid_ports);
        let brp_url = format!("http://127.0.0.1:{brp_port}");
        let ipc_url = format!("ws://127.0.0.1:{ipc_port}");

        let mut command = Command::new(&runtime_bin);
        command
            .arg("--mode")
            .arg("editor")
            .arg("--project")
            .arg(&summary.root_dir)
            .arg("--brp-port")
            .arg(brp_port.to_string())
            .arg("--ipc-port")
            .arg(ipc_port.to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if let Some(width) = viewport_width.filter(|&w| w >= MIN_VIEWPORT_DIMENSION) {
            command.arg("--viewport-width").arg(width.to_string());
        }
        if let Some(height) = viewport_height.filter(|&h| h >= MIN_VIEWPORT_DIMENSION) {
            command.arg("--viewport-height").arg(height.to_string());
        }

        if let Some(dir) = &engine_root {
            command.current_dir(dir);
        }

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                let msg = format!("Failed to spawn '{}': {err}", runtime_bin.display());
                self.mark_failed(Some(app), my_gen, msg.clone());
                return Err(msg);
            }
        };

        let pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| "supervisor state poisoned".to_owned())?;
            if guard.generation != my_gen {
                drop(guard);
                spawn_child_reaper(child);
                return Err("Engine Host startup was cancelled".to_owned());
            }
            guard.status.brp_port = Some(brp_port);
            guard.status.ipc_port = Some(ipc_port);
            guard.status.brp_url = Some(brp_url);
            guard.status.ipc_url = Some(ipc_url);
            guard.status.pid = Some(pid);
            guard.child = Some(child);
        }
        self.emit_status(app);

        let ready_signal = Arc::new((Mutex::new(false), Condvar::new()));
        if let Some(out) = stdout {
            self.spawn_stream_reader(
                app.clone(),
                my_gen,
                out,
                false,
                None,
                Some(Arc::clone(&ready_signal)),
            );
        }
        let stderr_done = stderr.map(|err| {
            let signal = Arc::new((Mutex::new(false), Condvar::new()));
            self.spawn_stream_reader(
                app.clone(),
                my_gen,
                err,
                true,
                Some(Arc::clone(&signal)),
                Some(Arc::clone(&ready_signal)),
            );
            signal
        });

        if let Err(err) =
            self.wait_until_ready(my_gen, brp_port, &ready_signal, stderr_done.as_ref())
        {
            self.mark_failed(Some(app), my_gen, err.clone());
            return Err(err);
        }

        let status = {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| "supervisor state poisoned".to_owned())?;
            if guard.generation != my_gen {
                return Err("Engine Host startup was cancelled".to_owned());
            }
            guard.status.state = EngineHostState::Running;
            guard.status.clone()
        };

        self.emit_status(app);
        self.push_log_with_flush(
            Some(app),
            "info",
            "supervisor",
            format!(
                "Engine Host ready (pid={pid}, brp=127.0.0.1:{brp_port}, ipc=127.0.0.1:{ipc_port})"
            ),
            true,
        );

        Ok(status)
    }

    fn stop_internal(&self, app: Option<&AppHandle>) -> EngineHostStatus {
        let (child_to_kill, status) = {
            let Ok(mut guard) = self.inner.lock() else {
                return EngineHostStatus::default();
            };
            guard.generation = guard.generation.wrapping_add(1);
            let child = guard.child.take();
            guard.status.state = EngineHostState::Stopped;
            guard.status.pid = None;
            guard.status.brp_port = None;
            guard.status.ipc_port = None;
            guard.status.brp_url = None;
            guard.status.ipc_url = None;
            guard.status.last_error = None;
            (child, guard.status.clone())
        };

        if let Some(mut child) = child_to_kill {
            let _ = child.kill();
            let _ = child.wait();
        }

        if let Some(app_handle) = app {
            self.flush_pending_logs(app_handle);
            let _ = app_handle.emit("engine-status", &status);
            self.push_log_with_flush(
                Some(app_handle),
                "info",
                "supervisor",
                "Engine Host stopped".to_owned(),
                true,
            );
        }

        status
    }

    fn current_generation(&self) -> u64 {
        self.inner
            .lock()
            .map_or(0, |guard| guard.generation)
    }

    fn is_generation(&self, expected: u64) -> bool {
        self.inner
            .lock()
            .is_ok_and(|guard| guard.generation == expected)
    }

    fn emit_status(&self, app: &AppHandle) {
        self.flush_pending_logs(app);
        let status = self.status();
        let _ = app.emit("engine-status", &status);
    }

    fn flush_pending_logs(&self, app: &AppHandle) {
        let batch = self
            .inner
            .lock()
            .ok()
            .and_then(|mut guard| guard.log_batch.take());
        if let Some(entries) = batch {
            let _ = app.emit("engine-logs-batch", &entries);
        }
    }

    fn spawn_log_flusher(&self, app: AppHandle) {
        let supervisor = self.clone();
        let app_for_thread = app.clone();
        let spawned = thread::Builder::new()
            .name("engine-log-flush".to_owned())
            .spawn(move || {
                loop {
                    let action = {
                        let Ok(mut guard) = supervisor.inner.lock() else {
                            break;
                        };
                        let now = Instant::now();
                        if let Some(batch) = guard.log_batch.take_if_due(now) {
                            Ok(Some(batch))
                        } else if let Some(wait) = guard.log_batch.time_until_due(now) {
                            Err(wait)
                        } else {
                            guard.flusher_running = false;
                            break;
                        }
                    };

                    match action {
                        Ok(Some(batch)) => {
                            let _ = app_for_thread.emit("engine-logs-batch", &batch);
                        }
                        Ok(None) => {}
                        Err(wait) => {
                            thread::sleep(wait.min(LOG_BATCH_FLUSH_INTERVAL));
                        }
                    }
                }
            });

        if spawned.is_err() {
            let batch = self.inner.lock().ok().and_then(|mut guard| {
                guard.flusher_running = false;
                guard.log_batch.take()
            });
            if let Some(entries) = batch {
                let _ = app.emit("engine-logs-batch", &entries);
            }
        }
    }

    fn push_log(&self, app: Option<&AppHandle>, level: &str, target: &str, message: String) {
        self.push_log_with_flush(app, level, target, message, false);
    }

    fn push_log_with_flush(
        &self,
        app: Option<&AppHandle>,
        level: &str,
        target: &str,
        message: String,
        flush_immediately: bool,
    ) {
        let entry = EngineLogMessage {
            timestamp_ms: now_millis(),
            level: level.to_owned(),
            target: target.to_owned(),
            message,
        };
        let action = if let Ok(mut guard) = self.inner.lock() {
            if guard.logs.len() >= MAX_LOG_ENTRIES {
                guard.logs.pop_front();
            }
            guard.logs.push_back(entry.clone());

            if app.is_some() {
                if let Some(batch) = guard.log_batch.push(entry, Instant::now(), flush_immediately)
                {
                    StreamLineAction::Emit(batch)
                } else if !guard.flusher_running {
                    guard.flusher_running = true;
                    StreamLineAction::SpawnFlusher
                } else {
                    StreamLineAction::Continue
                }
            } else {
                StreamLineAction::Continue
            }
        } else {
            StreamLineAction::Continue
        };

        if let Some(app_handle) = app {
            match action {
                StreamLineAction::Emit(batch) => {
                    let _ = app_handle.emit("engine-logs-batch", &batch);
                }
                StreamLineAction::SpawnFlusher => {
                    self.spawn_log_flusher(app_handle.clone());
                }
                StreamLineAction::Continue | StreamLineAction::Stop => {}
            }
        }
    }

    fn record_stream_line(
        &self,
        expected_gen: u64,
        is_stderr: bool,
        raw_trimmed: &str,
        level: &str,
        target: &str,
        message: String,
    ) -> StreamLineAction {
        let Ok(mut guard) = self.inner.lock() else {
            return StreamLineAction::Stop;
        };
        if guard.generation != expected_gen {
            return StreamLineAction::Stop;
        }
        if is_stderr {
            if guard.recent_stderr.len() >= MAX_RECENT_STDERR_LINES {
                guard.recent_stderr.pop_front();
            }
            guard.recent_stderr.push_back(raw_trimmed.to_owned());
        }

        let entry = EngineLogMessage {
            timestamp_ms: now_millis(),
            level: level.to_owned(),
            target: target.to_owned(),
            message,
        };
        if guard.logs.len() >= MAX_LOG_ENTRIES {
            guard.logs.pop_front();
        }
        guard.logs.push_back(entry.clone());

        if let Some(batch) = guard.log_batch.push(entry, Instant::now(), false) {
            StreamLineAction::Emit(batch)
        } else if !guard.flusher_running {
            guard.flusher_running = true;
            StreamLineAction::SpawnFlusher
        } else {
            StreamLineAction::Continue
        }
    }

    fn mark_failed(&self, app: Option<&AppHandle>, expected_gen: u64, reason: String) {
        let child_to_kill = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            if guard.generation != expected_gen {
                return;
            }
            let child = guard.child.take();
            guard.status.state = EngineHostState::Crashed;
            guard.status.pid = None;
            guard.status.last_error = Some(reason.clone());
            child
        };

        if let Some(mut child) = child_to_kill {
            let _ = child.kill();
            let _ = child.wait();
        }

        if let Some(app_handle) = app {
            self.emit_status(app_handle);
            self.push_log(Some(app_handle), "error", "supervisor", reason);
        }
    }

    fn recent_stderr_for_generation(&self, expected_gen: u64) -> Vec<String> {
        self.inner
            .lock()
            .ok()
            .filter(|guard| guard.generation == expected_gen)
            .map(|guard| guard.recent_stderr.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn verified_build_for(
        &self,
        bin_path: &Path,
        bin_mtime: SystemTime,
        bin_size: u64,
    ) -> Option<SystemTime> {
        self.inner
            .lock()
            .ok()
            .and_then(|guard| guard.verified_build.clone())
            .and_then(|cached| {
                (cached.bin_path == bin_path
                    && cached.bin_mtime == bin_mtime
                    && cached.bin_size == bin_size)
                    .then_some(cached.source_mtime)
            })
    }

    fn set_verified_build(
        &self,
        bin_path: PathBuf,
        source_mtime: SystemTime,
        bin_mtime: SystemTime,
        bin_size: u64,
    ) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.verified_build = Some(VerifiedBuildCache {
                bin_path,
                source_mtime,
                bin_mtime,
                bin_size,
            });
        }
    }

    fn spawn_stream_reader<R: Read + Send + 'static>(
        &self,
        app: AppHandle,
        my_gen: u64,
        reader: R,
        watch_exit: bool,
        done_signal: Option<Arc<(Mutex<bool>, Condvar)>>,
        ready_signal: Option<Arc<(Mutex<bool>, Condvar)>>,
    ) {
        let supervisor = self.clone();
        let thread_signal = done_signal.clone();
        let spawned = thread::Builder::new()
            .name(if watch_exit {
                "engine-stderr-log".to_owned()
            } else {
                "engine-stdout-log".to_owned()
            })
            .spawn(move || {
                struct SignalOnDrop(Option<Arc<(Mutex<bool>, Condvar)>>);
                impl Drop for SignalOnDrop {
                    fn drop(&mut self) {
                        if let Some(signal) = self.0.take() {
                            notify_signal(&signal);
                        }
                    }
                }

                let _signal_guard = SignalOnDrop(thread_signal);
                let buf = BufReader::new(reader);
                for line in buf.lines().map_while(Result::ok) {
                    let cleaned = strip_ansi_codes(&line);
                    let trimmed = cleaned.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if is_ready_sentinel_line(trimmed) {
                        if let Some(signal) = &ready_signal {
                            notify_signal(signal);
                        }
                        continue;
                    }
                    let (level, target, message) = parse_log_line(trimmed, watch_exit);
                    match supervisor.record_stream_line(
                        my_gen, watch_exit, trimmed, level, target, message,
                    ) {
                        StreamLineAction::Stop => break,
                        StreamLineAction::Continue => {}
                        StreamLineAction::Emit(batch) => {
                            let _ = app.emit("engine-logs-batch", &batch);
                        }
                        StreamLineAction::SpawnFlusher => {
                            supervisor.spawn_log_flusher(app.clone());
                        }
                    }
                }

                supervisor.flush_pending_logs(&app);
                drop(_signal_guard);

                if watch_exit {
                    supervisor.handle_unexpected_exit(&app, my_gen);
                }
            });

        if spawned.is_err()
            && let Some(signal) = done_signal
        {
            notify_signal(&signal);
        }
    }

    fn handle_unexpected_exit(&self, app: &AppHandle, expected_gen: u64) {
        let child_to_wait = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            if guard.generation != expected_gen || guard.status.state != EngineHostState::Running {
                return;
            }
            guard.child.take()
        };

        // Block on `child.wait()` strictly outside the supervisor mutex.
        let base_desc = if let Some(mut child) = child_to_wait {
            match child.wait() {
                Ok(exit) => format!("Engine Host exited unexpectedly ({exit})"),
                Err(err) => format!("Engine Host terminated unexpectedly: {err}"),
            }
        } else {
            "Engine Host terminated unexpectedly".to_owned()
        };

        let mut status_snapshot = None;
        let mut crashed_msg = None;

        if let Ok(mut guard) = self.inner.lock()
            && guard.generation == expected_gen
            && guard.status.state == EngineHostState::Running
        {
            let stderr_lines: Vec<String> = guard.recent_stderr.iter().cloned().collect();
            let exit_desc = append_stderr_summary(&base_desc, &stderr_lines);
            guard.status.state = EngineHostState::Crashed;
            guard.status.pid = None;
            guard.status.last_error = Some(exit_desc.clone());
            status_snapshot = Some(guard.status.clone());
            crashed_msg = Some(exit_desc);
        }

        if let Some(status) = status_snapshot {
            self.flush_pending_logs(app);
            let _ = app.emit("engine-status", &status);
        }
        if let Some(msg) = crashed_msg {
            self.push_log(Some(app), "error", "supervisor", msg);
        }
    }

    fn wait_until_ready(
        &self,
        expected_gen: u64,
        brp_port: u16,
        ready_signal: &Arc<(Mutex<bool>, Condvar)>,
        stderr_done: Option<&Arc<(Mutex<bool>, Condvar)>>,
    ) -> Result<(), String> {
        let deadline = Instant::now() + READY_TIMEOUT;
        let mut probe_interval = FALLBACK_PROBE_INITIAL;
        let mut next_fallback_probe = Instant::now();
        let mut ready_seen = false;

        while Instant::now() < deadline {
            let exited_status: Option<ExitStatus> = {
                let mut guard = self
                    .inner
                    .lock()
                    .map_err(|_| "supervisor state poisoned".to_owned())?;
                if guard.generation != expected_gen {
                    return Err("Engine Host startup was cancelled".to_owned());
                }
                if let Some(child) = guard.child.as_mut()
                    && let Ok(Some(exit_status)) = child.try_wait()
                {
                    Some(exit_status)
                } else {
                    None
                }
            };

            if let Some(exit_status) = exited_status {
                if let Some(signal) = stderr_done {
                    wait_for_signal_timeout(signal, STDERR_DRAIN_TIMEOUT);
                }
                let stderr_lines = self.recent_stderr_for_generation(expected_gen);
                return Err(format_early_exit_error(exit_status, &stderr_lines));
            }

            let now = Instant::now();
            let should_probe = if ready_seen {
                true
            } else if is_signaled(ready_signal) {
                ready_seen = true;
                true
            } else if now >= next_fallback_probe {
                next_fallback_probe = now + probe_interval;
                probe_interval = (probe_interval + Duration::from_millis(5)).min(FALLBACK_PROBE_MAX);
                true
            } else {
                false
            };

            if should_probe && probe_brp_ready(brp_port) {
                return Ok(());
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }

            if ready_seen {
                // `[BV9_READY]` already fired; yield briefly in case socket accept lags by a tick.
                thread::sleep(Duration::from_millis(5).min(remaining));
            } else {
                let until_probe = next_fallback_probe
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1));
                let wait_slice = READY_WAIT_SLICE.min(until_probe).min(remaining);
                if wait_for_signal_timeout(ready_signal, wait_slice) {
                    ready_seen = true;
                    if probe_brp_ready(brp_port) {
                        return Ok(());
                    }
                }
            }
        }

        Err(format!(
            "Timed out waiting {}s for Engine Host BRP on 127.0.0.1:{brp_port}",
            READY_TIMEOUT.as_secs()
        ))
    }
}

fn spawn_child_reaper(child: Child) {
    struct ReapOnDrop(Child);
    impl Drop for ReapOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let reaper = ReapOnDrop(child);
    let _ = thread::Builder::new()
        .name("engine-reaper".to_owned())
        .spawn(move || {
            drop(reaper);
        });
}

fn notify_signal(signal: &(Mutex<bool>, Condvar)) {
    if let Ok(mut done) = signal.0.lock() {
        *done = true;
        signal.1.notify_all();
    }
}

fn is_signaled(signal: &(Mutex<bool>, Condvar)) -> bool {
    signal.0.lock().is_ok_and(|done| *done)
}

fn wait_for_signal_timeout(signal: &(Mutex<bool>, Condvar), timeout: Duration) -> bool {
    let Ok(mut done) = signal.0.lock() else {
        return false;
    };
    if *done {
        return true;
    }
    let deadline = Instant::now() + timeout;
    while !*done {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        let Ok((guard, wait_result)) = signal.1.wait_timeout(done, remaining) else {
            return false;
        };
        done = guard;
        if *done {
            return true;
        }
        if wait_result.timed_out() {
            return false;
        }
    }
    true
}

fn is_ready_sentinel_line(line: &str) -> bool {
    line.trim_start().starts_with(READY_SENTINEL_PREFIX)
}

fn format_early_exit_error(exit_status: ExitStatus, stderr_lines: &[String]) -> String {
    let base = format!("Engine Host exited before BRP became ready ({exit_status})");
    append_stderr_summary(&base, stderr_lines)
}

fn append_stderr_summary(base: &str, stderr_lines: &[String]) -> String {
    let summary = summarize_stderr_lines(stderr_lines);
    if summary.is_empty() {
        base.to_owned()
    } else {
        format!("{base}: {summary}")
    }
}

fn summarize_stderr_lines(stderr_lines: &[String]) -> String {
    const MAX_LINES: usize = 4;
    const MAX_CHARS: usize = 600;

    let non_empty: Vec<&str> = stderr_lines
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if non_empty.is_empty() {
        return String::new();
    }

    // Prefer lines starting from the last explicit failure/panic marker when present.
    let start_idx = non_empty
        .iter()
        .rposition(|line| {
            line.contains("engine_runtime failed:")
                || line.contains("panicked at")
                || line.contains(" ERROR ")
        })
        .unwrap_or_else(|| non_empty.len().saturating_sub(MAX_LINES));

    let end_idx = (start_idx + MAX_LINES).min(non_empty.len());
    let mut joined = non_empty[start_idx..end_idx].join(" | ");
    if joined.chars().count() > MAX_CHARS {
        joined = joined.chars().take(MAX_CHARS).collect::<String>();
        joined.push_str("...");
    }
    joined
}

fn runtime_binary_name() -> &'static str {
    if cfg!(windows) {
        "engine_runtime.exe"
    } else {
        "engine_runtime"
    }
}

fn sibling_runtime_binary_for(exe_path: &Path, bin_name: &str) -> Option<PathBuf> {
    let sibling = exe_path.parent()?.join(bin_name);
    sibling.is_file().then_some(sibling)
}

fn sibling_runtime_binary(bin_name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    sibling_runtime_binary_for(&exe, bin_name)
}

fn verified_stamp_path(engine_root: &Path, is_release: bool) -> PathBuf {
    let profile = if is_release { "release" } else { "debug" };
    engine_root
        .join("target")
        .join(format!(".engine_runtime_verified_{profile}.stamp"))
}

fn system_time_to_nanos(time: SystemTime) -> Option<u128> {
    time.duration_since(UNIX_EPOCH).ok().map(|d| d.as_nanos())
}

fn nanos_to_system_time(nanos: u128) -> Option<SystemTime> {
    let secs = u64::try_from(nanos / 1_000_000_000).ok()?;
    let subsec_nanos = u32::try_from(nanos % 1_000_000_000).ok()?;
    UNIX_EPOCH.checked_add(Duration::new(secs, subsec_nanos))
}

fn read_verified_build_stamp(stamp_path: &Path) -> Option<VerifiedBuildStamp> {
    let content = fs::read_to_string(stamp_path).ok()?;
    let mut parts = content.split_ascii_whitespace();
    let source_mtime_nanos = parts.next()?.parse::<u128>().ok()?;
    let bin_mtime_nanos = parts.next()?.parse::<u128>().ok()?;
    let bin_size = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(VerifiedBuildStamp {
        source_mtime_nanos,
        bin_mtime_nanos,
        bin_size,
    })
}

fn read_verified_stamp_matching(
    stamp_path: &Path,
    bin_mtime: SystemTime,
    bin_size: u64,
) -> Option<SystemTime> {
    let bin_mtime_nanos = system_time_to_nanos(bin_mtime)?;
    let stamp = read_verified_build_stamp(stamp_path)?;
    if stamp.bin_mtime_nanos == bin_mtime_nanos && stamp.bin_size == bin_size {
        nanos_to_system_time(stamp.source_mtime_nanos)
    } else {
        None
    }
}

fn write_verified_build_stamp(
    stamp_path: &Path,
    source_mtime: SystemTime,
    bin_mtime: SystemTime,
    bin_size: u64,
) {
    let Some(source_nanos) = system_time_to_nanos(source_mtime) else {
        return;
    };
    let Some(bin_nanos) = system_time_to_nanos(bin_mtime) else {
        return;
    };
    let Some(parent) = stamp_path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let payload = format!("{source_nanos} {bin_nanos} {bin_size}\n");
    if let Ok(mut temp) = tempfile::NamedTempFile::new_in(parent)
        && temp.write_all(payload.as_bytes()).is_ok()
    {
        let _ = temp.persist(stamp_path);
    }
}

fn is_workspace_binary_fresh(
    supervisor: &EngineSupervisor,
    engine_root: &Path,
    bin_path: &Path,
    is_release: bool,
    newest_source_mtime: Option<SystemTime>,
) -> bool {
    let Ok(meta) = fs::metadata(bin_path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let Ok(bin_mtime) = meta.modified() else {
        return false;
    };
    let bin_size = meta.len();

    let verified_source = supervisor
        .verified_build_for(bin_path, bin_mtime, bin_size)
        .or_else(|| {
            let stamp_path = verified_stamp_path(engine_root, is_release);
            let stamped = read_verified_stamp_matching(&stamp_path, bin_mtime, bin_size)?;
            supervisor.set_verified_build(bin_path.to_path_buf(), stamped, bin_mtime, bin_size);
            Some(stamped)
        });

    let fresh = is_runtime_binary_fresh(bin_path, newest_source_mtime, verified_source);
    if fresh
        && verified_source.is_none()
        && let Some(source_mtime) = newest_source_mtime
    {
        supervisor.set_verified_build(bin_path.to_path_buf(), source_mtime, bin_mtime, bin_size);
    }
    fresh
}

fn select_fresh_workspace_binary(
    supervisor: &EngineSupervisor,
    engine_root: &Path,
    preferred_bin: &Path,
    preferred_is_release: bool,
    fallback_bin: &Path,
    fallback_is_release: bool,
    newest_source_mtime: Option<SystemTime>,
) -> Option<PathBuf> {
    if is_workspace_binary_fresh(
        supervisor,
        engine_root,
        preferred_bin,
        preferred_is_release,
        newest_source_mtime,
    ) {
        return Some(preferred_bin.to_path_buf());
    }

    // Prefer an already-fresh fallback binary (e.g. fresh release binary during dev)
    // before blocking on a rebuild.
    if is_workspace_binary_fresh(
        supervisor,
        engine_root,
        fallback_bin,
        fallback_is_release,
        newest_source_mtime,
    ) {
        return Some(fallback_bin.to_path_buf());
    }

    None
}

fn resolve_or_build_runtime_binary(
    supervisor: &EngineSupervisor,
    app: &AppHandle,
    engine_root: Option<&Path>,
    project_dir: &Path,
    my_gen: u64,
) -> Result<PathBuf, String> {
    if let Some(explicit) = std::env::var_os("BEVY9_RUNTIME_BIN") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return path.canonicalize().map_err(|err| err.to_string());
        }
        return Err(format!(
            "BEVY9_RUNTIME_BIN is not a file: {}",
            path.display()
        ));
    }

    if project_dir.join("rust_game/Cargo.toml").is_file() {
        return Err("This project uses a Rust plugin. Build its project host and launch the editor with BEVY9_RUNTIME_BIN pointing to that executable.".to_owned());
    }

    let bin_name = runtime_binary_name();

    if let Some(sibling) = sibling_runtime_binary(bin_name) {
        return Ok(sibling);
    }

    if let Some(root) = engine_root {
        let prefer_release = !cfg!(debug_assertions);
        let debug_bin = root.join("target/debug").join(bin_name);
        let release_bin = root.join("target/release").join(bin_name);
        let (preferred_bin, preferred_is_release, fallback_bin, fallback_is_release) =
            if prefer_release {
                (&release_bin, true, &debug_bin, false)
            } else {
                (&debug_bin, false, &release_bin, true)
            };

        let newest_source_mtime = latest_runtime_source_mtime(root);

        if let Some(fresh_bin) = select_fresh_workspace_binary(
            supervisor,
            root,
            preferred_bin,
            preferred_is_release,
            fallback_bin,
            fallback_is_release,
            newest_source_mtime,
        ) {
            return Ok(fresh_bin);
        }

        let build_cmd_label = if prefer_release {
            "cargo build --release -p engine_runtime"
        } else {
            "cargo build -p engine_runtime"
        };
        let reason = if preferred_bin.is_file() {
            format!("engine_runtime binary is out of date; running `{build_cmd_label}`...")
        } else {
            format!("engine_runtime binary not built yet; running `{build_cmd_label}`...")
        };
        supervisor.push_log_with_flush(Some(app), "info", "supervisor", reason, true);

        let manifest_path = root.join("Cargo.toml");
        let mut cmd = Command::new("cargo");
        cmd.arg("build");
        if prefer_release {
            cmd.arg("--release");
        }
        cmd.arg("--manifest-path")
            .arg(&manifest_path)
            .arg("-p")
            .arg("engine_runtime")
            .current_dir(root)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut build_child = cmd
            .spawn()
            .map_err(|err| format!("Failed to invoke `{build_cmd_label}`: {err}"))?;

        let mut stderr_tail = VecDeque::with_capacity(40);
        if let Some(stderr) = build_child.stderr.take() {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if !supervisor.is_generation(my_gen) {
                    let _ = build_child.kill();
                    let _ = build_child.wait();
                    return Err("Engine Host build cancelled".to_owned());
                }
                let cleaned = strip_ansi_codes(&line);
                let trimmed = cleaned.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if stderr_tail.len() >= 40 {
                    stderr_tail.pop_front();
                }
                stderr_tail.push_back(trimmed.to_owned());
                let level = if trimmed.starts_with("error") {
                    "error"
                } else {
                    "info"
                };
                supervisor.push_log(Some(app), level, "cargo", trimmed.to_owned());
            }
        }

        let status = build_child
            .wait()
            .map_err(|err| format!("Failed while waiting for `{build_cmd_label}`: {err}"))?;
        supervisor.flush_pending_logs(app);

        if !supervisor.is_generation(my_gen) {
            return Err("Engine Host build cancelled".to_owned());
        }

        if !status.success() {
            let tail_text = stderr_tail
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            return Err(format!("`{build_cmd_label}` failed ({status}):\n{tail_text}"));
        }

        if preferred_bin.is_file() {
            if let Some(source_mtime) = newest_source_mtime
                && let Ok(meta) = fs::metadata(preferred_bin)
                && let Ok(bin_mtime) = meta.modified()
            {
                let bin_size = meta.len();
                supervisor.set_verified_build(
                    preferred_bin.clone(),
                    source_mtime,
                    bin_mtime,
                    bin_size,
                );
                let stamp_path = verified_stamp_path(root, preferred_is_release);
                write_verified_build_stamp(&stamp_path, source_mtime, bin_mtime, bin_size);
            }
            return Ok(preferred_bin.clone());
        }
    }

    Err("Could not locate `engine_runtime` executable; set BEVY9_RUNTIME_BIN or run from the repository".to_owned())
}

fn is_runtime_binary_fresh(
    bin_path: &Path,
    newest_source_mtime: Option<SystemTime>,
    verified_source_mtime: Option<SystemTime>,
) -> bool {
    if !bin_path.is_file() {
        return false;
    }
    let Some(newest_source) = newest_source_mtime else {
        return true;
    };
    let Ok(bin_mtime) = fs::metadata(bin_path).and_then(|meta| meta.modified()) else {
        return false;
    };
    let effective_mtime = verified_source_mtime.map_or(bin_mtime, |verified| bin_mtime.max(verified));
    effective_mtime >= newest_source
}

fn latest_runtime_source_mtime(engine_root: &Path) -> Option<SystemTime> {
    let mut newest: Option<SystemTime> = None;

    for top_file in ["Cargo.toml", "Cargo.lock"] {
        record_file_mtime(&engine_root.join(top_file), &mut newest);
    }
    scan_dir_mtime(&engine_root.join(".cargo"), &mut newest);
    scan_dir_mtime(&engine_root.join("crates"), &mut newest);

    newest
}

fn record_file_mtime(path: &Path, newest: &mut Option<SystemTime>) {
    if let Ok(meta) = fs::metadata(path)
        && meta.is_file()
        && let Ok(modified) = meta.modified()
    {
        *newest = Some(newest.map_or(modified, |prev| prev.max(modified)));
    }
}

fn is_build_relevant_file(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if file_name == "Cargo.toml" {
        return true;
    }
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("rs")
                || ext.eq_ignore_ascii_case("wgsl")
                || ext.eq_ignore_ascii_case("ron")
                || ext.eq_ignore_ascii_case("json")
                || ext.eq_ignore_ascii_case("toml")
        })
}

fn scan_dir_mtime(dir: &Path, newest: &mut Option<SystemTime>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let name = entry.file_name();
            if matches!(
                name.to_str(),
                Some(
                    "target"
                        | "tests"
                        | "benches"
                        | "examples"
                        | ".git"
                        | "engine_build"
                        | "engine_player"
                )
            ) {
                continue;
            }
            scan_dir_mtime(&path, newest);
        } else if file_type.is_file()
            && is_build_relevant_file(&path)
            && let Ok(meta) = entry.metadata()
            && let Ok(modified) = meta.modified()
        {
            *newest = Some(newest.map_or(modified, |prev| prev.max(modified)));
        }
    }
}

fn allocate_port(preferred: u16) -> u16 {
    if let Ok(listener) = TcpListener::bind(("127.0.0.1", preferred)) {
        return listener.local_addr().map_or(preferred, |addr| addr.port());
    }
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .map_or(preferred, |addr| addr.port())
}

fn allocate_port_avoiding(preferred: u16, avoid: &[u16]) -> u16 {
    if !avoid.contains(&preferred)
        && let Ok(listener) = TcpListener::bind(("127.0.0.1", preferred))
        && let Ok(addr) = listener.local_addr()
        && !avoid.contains(&addr.port())
    {
        return addr.port();
    }
    for _ in 0..16 {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", 0))
            && let Ok(addr) = listener.local_addr()
            && !avoid.contains(&addr.port())
        {
            return addr.port();
        }
    }
    allocate_port(preferred)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrpProbeOutcome {
    Ready,
    MethodNotFound,
    NotReady,
}

fn parse_http_content_length(headers: &str) -> Option<usize> {
    for line in headers.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case("content-length") {
            return value.trim().parse::<usize>().ok();
        }
    }
    None
}

fn classify_brp_probe_response(raw: &[u8]) -> BrpProbeOutcome {
    let text = String::from_utf8_lossy(raw);
    if !(text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200")) {
        return BrpProbeOutcome::NotReady;
    }
    if let Some((_, body)) = text.split_once("\r\n\r\n") {
        let json_slice = body
            .find('{')
            .and_then(|start| body.rfind('}').map(|end| &body[start..=end]))
            .unwrap_or(body.trim());
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(json_slice)
            && json
                .get("error")
                .and_then(|err| err.get("code"))
                .and_then(serde_json::Value::as_i64)
                == Some(-32601)
        {
            return BrpProbeOutcome::MethodNotFound;
        }
    }
    BrpProbeOutcome::Ready
}

fn probe_brp_method(port: u16, method: &str, inspect_body: bool) -> BrpProbeOutcome {
    let addr = ([127, 0, 0, 1], port).into();
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, BRP_CONNECT_TIMEOUT) else {
        return BrpProbeOutcome::NotReady;
    };
    let _ = stream.set_read_timeout(Some(BRP_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(BRP_IO_TIMEOUT));

    let body = format!(r#"{{"jsonrpc":"2.0","id":0,"method":"{method}"}}"#);
    let req = format!(
        "POST / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return BrpProbeOutcome::NotReady;
    }

    let mut buf = [0u8; 4096];
    let mut total = 0usize;
    while total < buf.len() {
        match stream.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                if let Some(header_end) = buf[..total].windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&buf[..header_end]);
                    if !(headers.starts_with("HTTP/1.1 200") || headers.starts_with("HTTP/1.0 200"))
                    {
                        return BrpProbeOutcome::NotReady;
                    }
                    if !inspect_body {
                        return BrpProbeOutcome::Ready;
                    }
                    let body_bytes = &buf[header_end + 4..total];
                    if let Some(content_length) = parse_http_content_length(&headers) {
                        if body_bytes.len() >= content_length {
                            break;
                        }
                    } else if body_bytes.contains(&b'}') {
                        let body_text = String::from_utf8_lossy(body_bytes);
                        let json_slice = body_text
                            .find('{')
                            .and_then(|start| {
                                body_text.rfind('}').map(|end| &body_text[start..=end])
                            })
                            .unwrap_or(body_text.trim());
                        if serde_json::from_str::<serde_json::Value>(json_slice).is_ok() {
                            break;
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }

    if total == 0 {
        return BrpProbeOutcome::NotReady;
    }
    classify_brp_probe_response(&buf[..total])
}

fn probe_brp_ready(port: u16) -> bool {
    match probe_brp_method(port, "engine.health", true) {
        BrpProbeOutcome::Ready => true,
        BrpProbeOutcome::MethodNotFound => {
            matches!(
                probe_brp_method(port, "engine.world.tree", false),
                BrpProbeOutcome::Ready
            )
        }
        BrpProbeOutcome::NotReady => false,
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn strip_ansi_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for code_ch in chars.by_ref() {
                if ('@'..='~').contains(&code_ch) {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_log_line(line: &str, default_stderr: bool) -> (&'static str, &str, String) {
    for (token, level) in [
        (" ERROR ", "error"),
        (" WARN ", "warn"),
        (" INFO ", "info"),
        (" DEBUG ", "debug"),
        (" TRACE ", "trace"),
    ] {
        if let Some((_, rest)) = line.split_once(token) {
            let rest_trimmed = rest.trim();
            if let Some((target, msg)) = rest_trimmed.split_once(": ") {
                return (level, target.trim(), msg.trim().to_owned());
            }
            return (level, "engine_runtime", rest_trimmed.to_owned());
        }
    }

    let level = if default_stderr {
        if line.contains("panicked at")
            || line.starts_with("engine_runtime failed:")
            || line.starts_with("error:")
            || line.starts_with("Error:")
        {
            "error"
        } else {
            "warn"
        }
    } else {
        "info"
    };
    (level, "engine_runtime", line.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_log(level: &str, msg: &str) -> EngineLogMessage {
        EngineLogMessage {
            timestamp_ms: 1,
            level: level.to_owned(),
            target: "engine_runtime".to_owned(),
            message: msg.to_owned(),
        }
    }

    #[test]
    fn runtime_binary_freshness_detects_newer_crate_sources_and_ignores_tests() {
        let tmp = tempfile::tempdir().expect("tempdir should create");
        let root = tmp.path();
        let src_dir = root.join("crates/engine_scripting/src");
        let tests_dir = root.join("crates/engine_scripting/tests");
        let bin_dir = root.join("target/debug");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&tests_dir).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();

        fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(root.join("Cargo.lock"), "# lock\n").unwrap();
        fs::write(src_dir.join("lib.rs"), "// initial\n").unwrap();

        thread::sleep(Duration::from_millis(20));
        let bin_path = bin_dir.join("engine_runtime");
        fs::write(&bin_path, b"binary").unwrap();

        let newest_initial = latest_runtime_source_mtime(root);
        assert!(
            is_runtime_binary_fresh(&bin_path, newest_initial, None),
            "binary built after sources must be considered fresh"
        );

        // Editing an integration test file must not mark the runtime binary stale.
        thread::sleep(Duration::from_millis(20));
        fs::write(tests_dir.join("smoke.rs"), "// test only\n").unwrap();
        let newest_after_test_edit = latest_runtime_source_mtime(root);
        assert!(
            is_runtime_binary_fresh(&bin_path, newest_after_test_edit, None),
            "test-only edits should not invalidate engine_runtime binary"
        );

        // Editing a crate source file after the binary was built must mark the binary stale.
        thread::sleep(Duration::from_millis(20));
        fs::write(src_dir.join("lib.rs"), "// updated script component\n").unwrap();
        let newest_after_src_edit = latest_runtime_source_mtime(root);
        assert!(
            !is_runtime_binary_fresh(&bin_path, newest_after_src_edit, None),
            "source edits newer than binary must force rebuild"
        );

        // Once verified at `newest_after_src_edit`, it stays fresh until a newer edit arrives.
        assert!(is_runtime_binary_fresh(
            &bin_path,
            newest_after_src_edit,
            newest_after_src_edit
        ));
    }

    #[test]
    fn latest_runtime_source_mtime_ignores_non_runtime_crates_and_docs() {
        let tmp = tempfile::tempdir().expect("tempdir should create");
        let root = tmp.path();
        let render_src = root.join("crates/engine_render/src");
        let build_src = root.join("crates/engine_build/src");
        let player_src = root.join("crates/engine_player/src");
        let bin_dir = root.join("target/debug");
        fs::create_dir_all(&render_src).unwrap();
        fs::create_dir_all(&build_src).unwrap();
        fs::create_dir_all(&player_src).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();

        fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(render_src.join("lib.rs"), "// initial\n").unwrap();

        thread::sleep(Duration::from_millis(20));
        let bin_path = bin_dir.join("engine_runtime");
        fs::write(&bin_path, b"binary").unwrap();

        // Edits in engine_build, engine_player, and markdown docs must not invalidate freshness.
        thread::sleep(Duration::from_millis(20));
        fs::write(build_src.join("main.rs"), "// build tool edit\n").unwrap();
        fs::write(player_src.join("main.rs"), "// player edit\n").unwrap();
        fs::write(root.join("crates/engine_render/README.md"), "# docs\n").unwrap();
        fs::write(render_src.join("notes.txt"), "scratch\n").unwrap();

        let newest_after_ignored = latest_runtime_source_mtime(root);
        assert!(
            is_runtime_binary_fresh(&bin_path, newest_after_ignored, None),
            "engine_build, engine_player, and markdown/doc edits must not invalidate engine_runtime"
        );

        // Editing a WGSL shader inside a runtime dependency must invalidate freshness.
        thread::sleep(Duration::from_millis(20));
        fs::write(render_src.join("shader.wgsl"), "// shader edit\n").unwrap();
        let newest_after_wgsl = latest_runtime_source_mtime(root);
        assert!(
            !is_runtime_binary_fresh(&bin_path, newest_after_wgsl, None),
            "WGSL shader edits in runtime crates must invalidate engine_runtime"
        );
    }

    #[test]
    fn verified_build_stamp_roundtrips_and_invalidates_on_binary_or_source_change() {
        let tmp = tempfile::tempdir().expect("tempdir should create");
        let root = tmp.path();
        let src_dir = root.join("crates/engine_core/src");
        let bin_dir = root.join("target/debug");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();

        // Binary is older than source (simulating a no-op Cargo check that did not relink).
        let bin_path = bin_dir.join("engine_runtime");
        fs::write(&bin_path, b"bin-v1").unwrap();
        thread::sleep(Duration::from_millis(20));
        fs::write(src_dir.join("lib.rs"), "// touched\n").unwrap();

        let newest_source = latest_runtime_source_mtime(root).expect("source mtime");
        let meta = fs::metadata(&bin_path).unwrap();
        let bin_mtime = meta.modified().unwrap();
        let bin_size = meta.len();

        let stamp_path = verified_stamp_path(root, false);
        assert!(read_verified_stamp_matching(&stamp_path, bin_mtime, bin_size).is_none());

        write_verified_build_stamp(&stamp_path, newest_source, bin_mtime, bin_size);
        let loaded = read_verified_stamp_matching(&stamp_path, bin_mtime, bin_size)
            .expect("matching stamp must load");
        assert!(loaded >= newest_source);

        // A brand-new supervisor (simulating an editor restart) sees the binary as fresh via stamp.
        let fresh_supervisor = EngineSupervisor::new();
        assert!(is_workspace_binary_fresh(
            &fresh_supervisor,
            root,
            &bin_path,
            false,
            Some(newest_source),
        ));

        // A newer source edit invalidates freshness even with the stamp present.
        thread::sleep(Duration::from_millis(20));
        fs::write(src_dir.join("lib.rs"), "// newer edit\n").unwrap();
        let newer_source = latest_runtime_source_mtime(root).expect("newer source mtime");
        assert!(!is_workspace_binary_fresh(
            &fresh_supervisor,
            root,
            &bin_path,
            false,
            Some(newer_source),
        ));

        // Replacing the binary (size/mtime mismatch) invalidates the old stamp.
        fs::write(&bin_path, b"bin-v2-different-size").unwrap();
        let new_meta = fs::metadata(&bin_path).unwrap();
        assert!(
            read_verified_stamp_matching(&stamp_path, new_meta.modified().unwrap(), new_meta.len())
                .is_none()
        );
    }

    #[test]
    fn ready_sentinel_detector_matches_prefix_and_ignores_regular_logs() {
        assert!(is_ready_sentinel_line("[BV9_READY]"));
        assert!(is_ready_sentinel_line("[BV9_READY] brp=15702 ipc=15704"));
        assert!(is_ready_sentinel_line("  [BV9_READY] ok"));
        assert!(is_ready_sentinel_line(
            strip_ansi_codes("\x1b[32m[BV9_READY]\x1b[0m").trim()
        ));
        assert!(!is_ready_sentinel_line(
            "2026-12-08 INFO engine_runtime: listening"
        ));
        assert!(!is_ready_sentinel_line("something [BV9_READY] mid-line"));
    }

    #[test]
    fn log_batch_buffer_batches_and_flushes_on_size_error_and_interval() {
        let mut batcher = LogBatchBuffer::default();
        let t0 = Instant::now();

        // Info lines below threshold accumulate without flushing.
        for i in 0..(LOG_BATCH_MAX_SIZE - 1) {
            assert!(
                batcher
                    .push(sample_log("info", &format!("line {i}")), t0, false)
                    .is_none()
            );
        }
        // Reaching LOG_BATCH_MAX_SIZE flushes immediately.
        let flushed = batcher
            .push(sample_log("info", "line last"), t0, false)
            .expect("batch should flush at max size");
        assert_eq!(flushed.len(), LOG_BATCH_MAX_SIZE);
        assert!(batcher.take().is_none());

        // Error level flushes accumulated entries + the error immediately.
        assert!(
            batcher
                .push(sample_log("info", "before error"), t0, false)
                .is_none()
        );
        let err_batch = batcher
            .push(sample_log("error", "boom"), t0, false)
            .expect("error must flush immediately");
        assert_eq!(err_batch.len(), 2);
        assert_eq!(err_batch[1].level, "error");

        // Time-based flush triggers once LOG_BATCH_FLUSH_INTERVAL elapses.
        assert!(
            batcher
                .push(sample_log("info", "queued"), t0, false)
                .is_none()
        );
        assert!(
            batcher
                .take_if_due(t0 + Duration::from_millis(10))
                .is_none()
        );
        let due_batch = batcher
            .take_if_due(t0 + LOG_BATCH_FLUSH_INTERVAL)
            .expect("batch should flush when interval expires");
        assert_eq!(due_batch.len(), 1);
        assert_eq!(due_batch[0].message, "queued");
    }

    #[test]
    fn probe_brp_ready_uses_engine_health_and_falls_back_on_method_not_found() {
        // Case 1: Server supports `engine.health`.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 512];
            let n = stream.read(&mut req_buf).unwrap();
            let req = String::from_utf8_lossy(&req_buf[..n]);
            assert!(req.contains("engine.health"));
            let body = r#"{"jsonrpc":"2.0","id":0,"result":{"ok":true}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });
        assert!(probe_brp_ready(port));
        server.join().unwrap();

        // Case 2: Older binary returns -32601 for `engine.health`, then 200 for `engine.world.tree`.
        let legacy_listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let legacy_port = legacy_listener.local_addr().unwrap().port();
        let legacy_server = thread::spawn(move || {
            // First request: engine.health -> -32601
            let (mut s1, _) = legacy_listener.accept().unwrap();
            let mut b1 = [0u8; 512];
            let n1 = s1.read(&mut b1).unwrap();
            assert!(String::from_utf8_lossy(&b1[..n1]).contains("engine.health"));
            let err_body =
                r#"{"jsonrpc":"2.0","id":0,"error":{"code":-32601,"message":"Method not found"}}"#;
            let resp1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err_body}",
                err_body.len()
            );
            s1.write_all(resp1.as_bytes()).unwrap();

            // Second request: engine.world.tree -> 200 OK
            let (mut s2, _) = legacy_listener.accept().unwrap();
            let mut b2 = [0u8; 512];
            let n2 = s2.read(&mut b2).unwrap();
            assert!(String::from_utf8_lossy(&b2[..n2]).contains("engine.world.tree"));
            let ok_body = r#"{"jsonrpc":"2.0","id":0,"result":[]}"#;
            let resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ok_body}",
                ok_body.len()
            );
            s2.write_all(resp2.as_bytes()).unwrap();
        });
        assert!(probe_brp_ready(legacy_port));
        legacy_server.join().unwrap();
    }

    #[test]
    fn prefers_fresh_fallback_binary_when_preferred_is_stale_and_finds_sibling_binary() {
        let tmp = tempfile::tempdir().expect("tempdir should create");
        let root = tmp.path();
        let src_dir = root.join("crates/engine_core/src");
        let debug_dir = root.join("target/debug");
        let release_dir = root.join("target/release");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&debug_dir).unwrap();
        fs::create_dir_all(&release_dir).unwrap();

        // Stale debug binary built before source edit.
        let debug_bin = debug_dir.join("engine_runtime");
        fs::write(&debug_bin, b"stale-debug").unwrap();
        thread::sleep(Duration::from_millis(20));

        // Source edit makes debug binary stale.
        fs::write(src_dir.join("lib.rs"), "// updated\n").unwrap();
        thread::sleep(Duration::from_millis(20));

        // Fresh release binary built after source edit.
        let release_bin = release_dir.join("engine_runtime");
        fs::write(&release_bin, b"fresh-release").unwrap();

        let newest = latest_runtime_source_mtime(root);
        let sup = EngineSupervisor::new();
        let selected =
            select_fresh_workspace_binary(&sup, root, &debug_bin, false, &release_bin, true, newest);
        assert_eq!(
            selected.as_deref(),
            Some(release_bin.as_path()),
            "must select fresh fallback binary instead of rebuilding stale preferred binary"
        );

        // Sibling binary next to packaged executable is discovered immediately.
        let dist_dir = root.join("dist");
        fs::create_dir_all(&dist_dir).unwrap();
        let fake_exe = dist_dir.join("bevy9_editor");
        let sibling_rt = dist_dir.join("engine_runtime");
        fs::write(&fake_exe, b"editor").unwrap();
        assert!(sibling_runtime_binary_for(&fake_exe, "engine_runtime").is_none());
        fs::write(&sibling_rt, b"runtime").unwrap();
        assert_eq!(
            sibling_runtime_binary_for(&fake_exe, "engine_runtime"),
            Some(sibling_rt)
        );
    }

    #[test]
    fn prewarm_binary_leaves_supervisor_stopped_and_generation_zero() {
        let sup = EngineSupervisor::new();
        sup.prewarm_binary();
        assert_eq!(sup.status().state, EngineHostState::Stopped);
        assert_eq!(sup.current_generation(), 0);
    }

    #[test]
    fn allocate_port_avoiding_skips_reserved_ports() {
        let first = allocate_port_avoiding(PREFERRED_BRP_PORT, &[]);
        let second = allocate_port_avoiding(first, &[first]);
        assert_ne!(first, second);
    }

    #[test]
    fn summarize_stderr_surfaces_runtime_failure_and_panics() {
        let lines = vec![
            "2026-11-28T11:20:30Z  INFO bevy_app: starting".to_owned(),
            "engine_runtime failed: failed to parse level RON: no registration found for `engine_scripting::component::ScriptComponent`".to_owned(),
        ];
        let summary = append_stderr_summary(
            "Engine Host exited before BRP became ready (exit status: 1)",
            &lines,
        );
        assert!(summary.contains("exit status: 1"));
        assert!(summary.contains("engine_runtime failed:"));
        assert!(summary.contains("ScriptComponent"));

        let empty = append_stderr_summary(
            "Engine Host exited before BRP became ready (exit status: 1)",
            &[],
        );
        assert_eq!(
            empty,
            "Engine Host exited before BRP became ready (exit status: 1)"
        );
    }

    #[test]
    fn parse_log_line_marks_runtime_errors_and_panics_as_error() {
        let (level, target, msg) = parse_log_line(
            "engine_runtime failed: failed to parse level RON",
            true,
        );
        assert_eq!(level, "error");
        assert_eq!(target, "engine_runtime");
        assert!(msg.contains("failed to parse level RON"));

        let (panic_level, _, _) =
            parse_log_line("thread 'main' panicked at crates/foo.rs:10:5:", true);
        assert_eq!(panic_level, "error");
    }
}
