//! Supervisor and worker handle managing isolated `mathrix worker --stdio` subprocesses.
//!
//! Features (ADR-0006 & Sprint 1 Contract v1.1 §8.1):
//! - `Hello { build_id }` / `HelloAck` handshake refusing version skew.
//! - Dedicated pipe reader thread enabling non-blocking timeouts, 25 ms RSS watchdog polling,
//!   and 100 ms polite-cancel → hard-kill (`TerminateJobObject` / `SIGKILL`) escalation.
//! - Pre-spawned warm standby worker with automatic [`SessionLogDto`] replay after kills.
//! - Deterministic exit-code-42 (`_exit(42)` / `ExitProcess(42)`) mapping to
//!   [`ErrorKind::MemoryLimit`].

use std::io::{self, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use mathrix_proto::{
    ErrorDto, ErrorKind, Frame, ProtoError, Request, RequestBody, Response, SessionLogDto,
    current_build_id, read_frame, write_frame,
};

use crate::os::{MEMORY_LIMIT_EXIT_CODE, ProcessGuard};

/// Polite cancellation grace window before OS hard-kill escalation.
pub const CANCEL_GRACE_PERIOD: Duration = Duration::from_millis(100);

/// Supervisor polling interval for deadlines, cancellation, and RSS watchdog checks.
const WATCHDOG_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Worker scheduling lane (ADR-0006: interactive fast lane vs. heavy long-running lane).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum WorkerKind {
    Interactive,
    Heavy,
}

/// Resource ceilings enforced on each worker subprocess.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Memory cap in `MiB` (`0` disables the limit; default `2048`).
    pub mem_mib: u64,
    /// Hard wall-clock timeout per job.
    pub timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            mem_mib: 2048,
            timeout: Duration::from_secs(15),
        }
    }
}

/// Active handle to a single `mathrix worker --stdio` subprocess.
#[derive(Debug)]
pub struct WorkerHandle {
    kind: WorkerKind,
    limits: Limits,
    exe_path: PathBuf,
    child: Child,
    guard: Option<ProcessGuard>,
    stdin: Arc<Mutex<ChildStdin>>,
    rx: mpsc::Receiver<Result<Option<Frame>, ProtoError>>,
    _reader: JoinHandle<()>,
    alive: bool,
}

impl WorkerHandle {
    /// Spawns `current_exe() worker --stdio` with the given lane and resource limits,
    /// attaches OS isolation guards, and completes the `Hello { build_id }` handshake.
    pub fn spawn(kind: WorkerKind, limits: Limits) -> Result<Self, ErrorDto> {
        let exe = std::env::current_exe().map_err(|e| ErrorDto {
            kind: ErrorKind::Internal,
            message: format!("failed to locate current executable: {e}"),
            span: None,
        })?;
        Self::spawn_exe(exe, kind, limits, current_build_id())
    }

    /// Spawns an explicit worker executable with an explicit expected `build_id`
    /// (useful for integration tests verifying `build_id` mismatch refusal).
    pub fn spawn_exe(
        exe_path: PathBuf,
        kind: WorkerKind,
        limits: Limits,
        expected_build_id: &str,
    ) -> Result<Self, ErrorDto> {
        let mut cmd = Command::new(&exe_path);
        cmd.arg("worker").arg("--stdio");
        if limits.mem_mib > 0 {
            cmd.arg("--mem").arg(limits.mem_mib.to_string());
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());

        ProcessGuard::configure_command(&mut cmd, limits.mem_mib);

        let mut child = cmd.spawn().map_err(|e| ErrorDto {
            kind: ErrorKind::Internal,
            message: format!("failed to spawn worker `{}`: {e}", exe_path.display()),
            span: None,
        })?;

        let guard = ProcessGuard::attach_child(&child, limits.mem_mib).ok();

        let stdin = child.stdin.take().ok_or_else(|| ErrorDto {
            kind: ErrorKind::Internal,
            message: "worker stdin pipe unavailable".to_owned(),
            span: None,
        })?;
        let stdout = child.stdout.take().ok_or_else(|| ErrorDto {
            kind: ErrorKind::Internal,
            message: "worker stdout pipe unavailable".to_owned(),
            span: None,
        })?;

        let (tx, rx) = mpsc::channel();
        let reader = thread::Builder::new()
            .name("mathrix-worker-rx".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    match read_frame(&mut reader) {
                        Ok(Some(frame)) => {
                            if tx.send(Ok(Some(frame))).is_err() {
                                break;
                            }
                        }
                        Ok(None) => {
                            let _ = tx.send(Ok(None));
                            break;
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            break;
                        }
                    }
                }
            })
            .map_err(|e| ErrorDto {
                kind: ErrorKind::Internal,
                message: format!("failed to spawn worker reader thread: {e}"),
                span: None,
            })?;

        let mut handle = Self {
            kind,
            limits,
            exe_path,
            child,
            guard,
            stdin: Arc::new(Mutex::new(stdin)),
            rx,
            _reader: reader,
            alive: true,
        };

        handle.handshake(expected_build_id)?;
        Ok(handle)
    }

    fn handshake(&mut self, expected_build_id: &str) -> Result<(), ErrorDto> {
        self.send_frame(&Frame::Hello {
            build_id: expected_build_id.to_owned(),
        })?;

        let deadline = Duration::from_secs(5);
        match self.rx.recv_timeout(deadline) {
            Ok(Ok(Some(Frame::HelloAck { build_id }))) => {
                if build_id != expected_build_id {
                    self.kill();
                    return Err(ErrorDto {
                        kind: ErrorKind::Internal,
                        message: format!(
                            "worker build_id mismatch: expected `{expected_build_id}`, got `{build_id}`"
                        ),
                        span: None,
                    });
                }
                Ok(())
            }
            Ok(Ok(Some(Frame::Response(resp)))) => {
                self.kill();
                match resp.result {
                    Err(err) => Err(err),
                    Ok(_) => Err(ErrorDto {
                        kind: ErrorKind::Internal,
                        message: "unexpected response during worker handshake".to_owned(),
                        span: None,
                    }),
                }
            }
            Ok(Ok(Some(other))) => {
                self.kill();
                Err(ErrorDto {
                    kind: ErrorKind::Internal,
                    message: format!("unexpected frame during handshake: {other:?}"),
                    span: None,
                })
            }
            Ok(Ok(None)) => {
                let err = self.classify_exit("worker closed pipe during handshake");
                self.alive = false;
                Err(err)
            }
            Ok(Err(e)) => {
                self.kill();
                Err(ErrorDto {
                    kind: ErrorKind::Internal,
                    message: format!("handshake protocol error: {e}"),
                    span: None,
                })
            }
            Err(_) => {
                self.kill();
                Err(ErrorDto {
                    kind: ErrorKind::Timeout,
                    message: "worker handshake timed out".to_owned(),
                    span: None,
                })
            }
        }
    }

    /// Sends a single MXP1 frame to the worker stdin.
    pub fn send_frame(&self, frame: &Frame) -> Result<(), ErrorDto> {
        let mut stdin = self.stdin.lock().map_err(|_| ErrorDto {
            kind: ErrorKind::Internal,
            message: "worker stdin mutex poisoned".to_owned(),
            span: None,
        })?;
        write_frame(&mut *stdin, frame).map_err(|e| ErrorDto {
            kind: ErrorKind::Internal,
            message: format!("failed to write frame to worker: {e}"),
            span: None,
        })
    }

    /// Sends a polite `Cancel { job_id }` frame to the worker without killing it.
    pub fn send_cancel(&self, job_id: u64) -> Result<(), ErrorDto> {
        self.send_frame(&Frame::Cancel { job_id })
    }

    /// Returns a thread-safe clone of the worker stdin handle for out-of-band cancellation.
    pub fn cancel_sender(&self) -> CancelHandle {
        CancelHandle {
            stdin: Arc::clone(&self.stdin),
        }
    }

    /// Executes a request synchronously with deadline, RSS watchdog, and optional external
    /// cancellation flag (escalating polite `Cancel` → 100 ms grace → OS hard-kill).
    pub fn execute(&mut self, req: Request, external_cancel: Option<&AtomicBool>) -> Response {
        let job_id = req.job_id;
        let session_rev = req.session_rev;

        if let Err(err) = self.send_frame(&Frame::Request(req)) {
            self.alive = false;
            return Response {
                job_id,
                session_rev,
                result: Err(err),
            };
        }

        let start = Instant::now();
        let mem_limit_bytes = self.limits.mem_mib.saturating_mul(1024 * 1024);
        let mut cancel_sent_at: Option<Instant> = None;

        loop {
            // Layer 3 supervisor RSS check (catches non-Rust malloc/mmap bypasses on all OSes).
            if mem_limit_bytes > 0
                && let Some(guard) = &self.guard
                && let Some(rss) = guard.rss_bytes(&self.child)
                && rss > mem_limit_bytes
            {
                self.kill();
                return Response {
                    job_id,
                    session_rev,
                    result: Err(ErrorDto {
                        kind: ErrorKind::MemoryLimit,
                        message: format!(
                            "worker RSS ({} MiB) exceeded limit ({} MiB)",
                            rss / (1024 * 1024),
                            self.limits.mem_mib
                        ),
                        span: None,
                    }),
                };
            }

            // External cancellation escalation: polite Cancel -> 100 ms grace -> OS hard kill.
            if let Some(flag) = external_cancel
                && flag.load(Ordering::Relaxed)
            {
                match cancel_sent_at {
                    None => {
                        let _ = self.send_cancel(job_id);
                        cancel_sent_at = Some(Instant::now());
                    }
                    Some(t0) if t0.elapsed() >= CANCEL_GRACE_PERIOD => {
                        self.kill();
                        return Response {
                            job_id,
                            session_rev,
                            result: Err(ErrorDto {
                                kind: ErrorKind::Cancelled,
                                message: "worker did not respond within 100 ms grace; hard-killed"
                                    .to_owned(),
                                span: None,
                            }),
                        };
                    }
                    Some(_) => {}
                }
            }

            // Wall-clock timeout enforcement.
            if start.elapsed() >= self.limits.timeout {
                let _ = self.send_cancel(job_id);
                // Give brief polite window; if worker cancelled cleanly, keep it alive
                // but still report `ErrorKind::Timeout` to the caller!
                if let Ok(Ok(Some(Frame::Response(mut resp)))) =
                    self.rx.recv_timeout(CANCEL_GRACE_PERIOD)
                {
                    if matches!(
                        &resp.result,
                        Err(ErrorDto {
                            kind: ErrorKind::Cancelled,
                            ..
                        })
                    ) {
                        resp.result = Err(ErrorDto {
                            kind: ErrorKind::Timeout,
                            message: format!(
                                "computation exceeded timeout of {} ms",
                                self.limits.timeout.as_millis()
                            ),
                            span: None,
                        });
                    }
                    return *resp;
                }
                self.kill();
                return Response {
                    job_id,
                    session_rev,
                    result: Err(ErrorDto {
                        kind: ErrorKind::Timeout,
                        message: format!(
                            "computation exceeded timeout of {} ms",
                            self.limits.timeout.as_millis()
                        ),
                        span: None,
                    }),
                };
            }

            match self.rx.recv_timeout(WATCHDOG_POLL_INTERVAL) {
                Ok(Ok(Some(Frame::Response(resp)))) => {
                    return *resp;
                }
                Ok(Ok(Some(Frame::Progress { .. } | Frame::Pong)))
                | Err(mpsc::RecvTimeoutError::Timeout) => {
                    // Progress/pong/poll ticks are non-terminal; continue watchdog loop.
                }
                Ok(Ok(Some(other))) => {
                    self.kill();
                    return Response {
                        job_id,
                        session_rev,
                        result: Err(ErrorDto {
                            kind: ErrorKind::Internal,
                            message: format!("unexpected worker frame: {other:?}"),
                            span: None,
                        }),
                    };
                }
                Ok(Ok(None)) => {
                    let err = self.classify_exit("worker terminated unexpectedly");
                    self.alive = false;
                    return Response {
                        job_id,
                        session_rev,
                        result: Err(err),
                    };
                }
                Ok(Err(e)) => {
                    let msg = format!("worker protocol error: {e}");
                    let err = if let Ok(Some(status)) = self.child.try_wait() {
                        if let Some(guard) = &mut self.guard {
                            guard.mark_reaped();
                        }
                        self.alive = false;
                        self.classify_exit_status(Some(status), &msg)
                    } else {
                        self.kill();
                        ErrorDto {
                            kind: ErrorKind::Internal,
                            message: msg,
                            span: None,
                        }
                    };
                    return Response {
                        job_id,
                        session_rev,
                        result: Err(err),
                    };
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let err = self.classify_exit("worker channel disconnected");
                    self.alive = false;
                    return Response {
                        job_id,
                        session_rev,
                        result: Err(err),
                    };
                }
            }
        }
    }

    /// Gracefully shuts down the worker subprocess.
    pub fn shutdown(&mut self) {
        if self.alive {
            let _ = self.send_frame(&Frame::Shutdown);
            let _ = self.rx.recv_timeout(Duration::from_millis(100));
            if self.child.try_wait().ok().flatten().is_none() {
                self.kill();
            } else {
                self.alive = false;
            }
        }
    }

    /// Hard-kills the worker subprocess via OS Job Object (`TerminateJobObject`) or `SIGKILL`.
    pub fn kill(&mut self) {
        if let Some(guard) = &mut self.guard {
            let _ = guard.hard_kill(&mut self.child);
        } else {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        self.alive = false;
    }

    /// Returns `true` if the worker subprocess is still believed alive.
    pub fn is_alive(&self) -> bool {
        self.alive
    }

    /// Returns this worker's lane.
    pub fn kind(&self) -> WorkerKind {
        self.kind
    }

    /// Returns the executable path used to spawn this worker.
    pub fn exe_path(&self) -> &PathBuf {
        &self.exe_path
    }

    fn classify_exit(&mut self, fallback: &str) -> ErrorDto {
        let status = self.child.wait().ok();
        if let Some(guard) = &mut self.guard {
            guard.mark_reaped();
        }
        self.classify_exit_status(status, fallback)
    }

    fn classify_exit_status(
        &self,
        status: Option<std::process::ExitStatus>,
        fallback: &str,
    ) -> ErrorDto {
        // Windows Job Object memory termination can yield STATUS_NO_MEMORY / STATUS_STACK_OVERFLOW.
        const STATUS_NO_MEMORY: i32 = -1_073_741_801_i32; // 0xC000_0017
        const STATUS_STACK_OVERFLOW: i32 = -1_073_741_571_i32; // 0xC000_00FD

        let code = status.and_then(|st| st.code());
        if code == Some(MEMORY_LIMIT_EXIT_CODE) {
            return ErrorDto {
                kind: ErrorKind::MemoryLimit,
                message: format!(
                    "worker exceeded memory budget ({} MiB) and exited safely (code {MEMORY_LIMIT_EXIT_CODE})",
                    self.limits.mem_mib
                ),
                span: None,
            };
        }
        if let Some(c) = code {
            if c == STATUS_NO_MEMORY || c == STATUS_STACK_OVERFLOW {
                return ErrorDto {
                    kind: ErrorKind::MemoryLimit,
                    message: format!(
                        "worker exceeded OS memory/stack limit (exit code {c:#x}) and was stopped safely"
                    ),
                    span: None,
                };
            }
            return ErrorDto {
                kind: ErrorKind::Internal,
                message: format!("{fallback} (exit code {c})"),
                span: None,
            };
        }
        ErrorDto {
            kind: ErrorKind::Internal,
            message: fallback.to_owned(),
            span: None,
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        if self.alive {
            self.shutdown();
        }
    }
}

/// Thread-safe handle allowing another thread (such as a UI Cancel button) to send a polite
/// `Cancel { job_id }` frame immediately.
#[derive(Clone, Debug)]
pub struct CancelHandle {
    stdin: Arc<Mutex<ChildStdin>>,
}

impl CancelHandle {
    /// Sends a polite `Cancel { job_id }` frame to the worker.
    pub fn cancel(&self, job_id: u64) -> io::Result<()> {
        let mut stdin = self
            .stdin
            .lock()
            .map_err(|_| io::Error::other("stdin mutex poisoned"))?;
        write_frame(&mut *stdin, &Frame::Cancel { job_id })
            .map_err(|e| io::Error::other(e.to_string()))
    }
}

/// Fault-tolerant worker supervisor owning an active worker, a pre-spawned warm standby,
/// and the authoritative [`SessionLogDto`] replayed automatically after any kill or crash.
#[derive(Debug)]
pub struct Supervisor {
    kind: WorkerKind,
    limits: Limits,
    exe_path: PathBuf,
    active: Option<WorkerHandle>,
    spare: Option<WorkerHandle>,
    session: SessionLogDto,
    next_job_id: u64,
}

impl Supervisor {
    /// Starts a supervisor with one active worker and one pre-spawned warm standby worker.
    pub fn start(kind: WorkerKind, limits: Limits) -> Result<Self, ErrorDto> {
        let exe = std::env::current_exe().map_err(|e| ErrorDto {
            kind: ErrorKind::Internal,
            message: format!("failed to locate current executable: {e}"),
            span: None,
        })?;
        Self::start_exe(exe, kind, limits, true)
    }

    /// Starts a supervisor using an explicit worker executable (optional warm spare).
    pub fn start_exe(
        exe_path: PathBuf,
        kind: WorkerKind,
        limits: Limits,
        prewarm_spare: bool,
    ) -> Result<Self, ErrorDto> {
        let active = WorkerHandle::spawn_exe(exe_path.clone(), kind, limits, current_build_id())?;
        let spare = if prewarm_spare {
            WorkerHandle::spawn_exe(exe_path.clone(), kind, limits, current_build_id()).ok()
        } else {
            None
        };
        Ok(Self {
            kind,
            limits,
            exe_path,
            active: Some(active),
            spare,
            session: SessionLogDto::default(),
            next_job_id: 1,
        })
    }

    /// Updates the authoritative [`SessionLogDto`] and replays it to the active worker.
    pub fn set_session(&mut self, log: SessionLogDto) -> Result<(), ErrorDto> {
        self.session = log.clone();
        self.ensure_active()?;
        let job_id = self.alloc_job_id();
        let req = Request {
            job_id,
            session_rev: self.session.session_rev,
            body: RequestBody::Replay { log },
        };
        let resp = self
            .active
            .as_mut()
            .expect("active ensured")
            .execute(req, None);
        resp.result.map(|_| ())
    }

    /// Executes a request on the active worker, automatically promoting the warm standby
    /// and replaying [`SessionLogDto`] if the worker died or was hard-killed.
    pub fn run(&mut self, body: RequestBody, external_cancel: Option<&AtomicBool>) -> Response {
        if let Err(err) = self.ensure_active() {
            return Response {
                job_id: 0,
                session_rev: self.session.session_rev,
                result: Err(err),
            };
        }
        let job_id = self.alloc_job_id();
        let req = Request {
            job_id,
            session_rev: self.session.session_rev,
            body,
        };
        let resp = self
            .active
            .as_mut()
            .expect("active ensured")
            .execute(req, external_cancel);

        // If the active worker was killed or crashed, promote warm spare immediately so
        // the next user cell experiences zero cold-start delay.
        if !self.active.as_ref().is_some_and(WorkerHandle::is_alive) {
            self.active = None;
            let _ = self.promote_spare();
        }
        resp
    }

    fn alloc_job_id(&mut self) -> u64 {
        let id = self.next_job_id;
        self.next_job_id = self.next_job_id.wrapping_add(1).max(1);
        id
    }

    fn ensure_active(&mut self) -> Result<(), ErrorDto> {
        if self.active.as_ref().is_some_and(WorkerHandle::is_alive) {
            return Ok(());
        }
        self.promote_spare()
    }

    fn promote_spare(&mut self) -> Result<(), ErrorDto> {
        let mut next = match self.spare.take() {
            Some(s) if s.is_alive() => s,
            _ => WorkerHandle::spawn_exe(
                self.exe_path.clone(),
                self.kind,
                self.limits,
                current_build_id(),
            )?,
        };

        // Replay authoritative session journal into the fresh worker.
        if self.session.session_rev > 0
            || !self.session.definitions.is_empty()
            || !self.session.assumptions.is_empty()
        {
            let job_id = self.alloc_job_id();
            let replay = Request {
                job_id,
                session_rev: self.session.session_rev,
                body: RequestBody::Replay {
                    log: self.session.clone(),
                },
            };
            let _ = next.execute(replay, None);
        }

        self.active = Some(next);
        // Replenish warm standby for the next cancellation.
        if self.spare.is_none() {
            self.spare = WorkerHandle::spawn_exe(
                self.exe_path.clone(),
                self.kind,
                self.limits,
                current_build_id(),
            )
            .ok();
        }
        Ok(())
    }
}
