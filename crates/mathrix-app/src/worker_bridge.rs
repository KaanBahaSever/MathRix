//! Non-blocking bridge between the 120 FPS GPUI thread and the isolated `mathrix worker`
//! supervisor (`Supervisor` + warm standby + hard-kill cancellation).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mathrix_proto::{ErrorDto, ErrorKind, RequestBody, Response};
use mathrix_worker::{Limits, Supervisor, WorkerKind};

/// Thread-safe handle to the isolated worker subprocess supervisor.
///
/// All blocking MXP1 IPC executes strictly on GPUI's background executor threads so the
/// UI render loop never stalls.
#[derive(Clone, Debug)]
pub(crate) struct WorkerBridge {
    supervisor: Arc<Mutex<Option<Supervisor>>>,
    active_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    limits: Limits,
}

impl Default for WorkerBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerBridge {
    /// Creates a bridge whose worker supervisor starts lazily on the background thread.
    pub(crate) fn new() -> Self {
        Self {
            supervisor: Arc::new(Mutex::new(None)),
            active_cancel: Arc::new(Mutex::new(None)),
            limits: Limits {
                mem_mib: 2048,
                timeout: Duration::from_secs(30),
            },
        }
    }

    /// Triggers cancellation on the currently running worker job (if any).
    ///
    /// Inside `WorkerHandle::execute`, this sends a polite MXP1 `Cancel { job_id }` frame
    /// immediately and escalates to OS hard-kill (`TerminateJobObject` / `SIGKILL`) after
    /// 100 ms, promoting the pre-warmed standby worker transparently.
    pub(crate) fn cancel_active(&self) -> bool {
        if let Ok(guard) = self.active_cancel.lock()
            && let Some(flag) = guard.as_ref()
        {
            flag.store(true, Ordering::Release);
            return true;
        }
        false
    }

    /// Executes a request on the background supervisor, publishing `cancel_flag` strictly after
    /// acquiring the supervisor lock so queued jobs never clobber a running job's cancel flag.
    ///
    /// Call ONLY from a background thread (never the GPUI UI thread).
    pub(crate) fn run_blocking(
        &self,
        body: RequestBody,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Response {
        let Ok(mut guard) = self.supervisor.lock() else {
            return Response {
                job_id: 0,
                session_rev: 0,
                result: Err(ErrorDto {
                    kind: ErrorKind::Internal,
                    message: "worker supervisor lock poisoned".to_owned(),
                    span: None,
                }),
            };
        };

        // If cancelled while waiting in the queue behind an earlier job, bail immediately.
        if cancel_flag.load(Ordering::Acquire) {
            return Response {
                job_id: 0,
                session_rev: 0,
                result: Err(ErrorDto {
                    kind: ErrorKind::Cancelled,
                    message: "cancelled before execution".to_owned(),
                    span: None,
                }),
            };
        }

        if let Ok(mut slot) = self.active_cancel.lock() {
            *slot = Some(Arc::clone(cancel_flag));
        }

        let response = {
            if guard.is_none() {
                match Supervisor::start(WorkerKind::Interactive, self.limits) {
                    Ok(sup) => *guard = Some(sup),
                    Err(err) => {
                        if let Ok(mut slot) = self.active_cancel.lock()
                            && slot
                                .as_ref()
                                .is_some_and(|cur| Arc::ptr_eq(cur, cancel_flag))
                        {
                            *slot = None;
                        }
                        return Response {
                            job_id: 0,
                            session_rev: 0,
                            result: Err(err),
                        };
                    }
                }
            }

            match guard.as_mut() {
                Some(sup) => sup.run(body, Some(cancel_flag.as_ref())),
                None => Response {
                    job_id: 0,
                    session_rev: 0,
                    result: Err(ErrorDto {
                        kind: ErrorKind::Internal,
                        message: "worker supervisor unavailable".to_owned(),
                        span: None,
                    }),
                },
            }
        };

        if let Ok(mut slot) = self.active_cancel.lock()
            && slot
                .as_ref()
                .is_some_and(|cur| Arc::ptr_eq(cur, cancel_flag))
        {
            *slot = None;
        }

        response
    }
}
