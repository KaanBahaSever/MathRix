//! OS-level process isolation, hard-kill cancellation, and worker memory guard.
//!
//! This module (`mathrix_worker::os`) is the **ONLY** place in the Sprint 1 workspace
//! permitted to contain `unsafe` code (Sprint 1 Contract v1.1 §0). Every `unsafe` block
//! must carry an explicit `// SAFETY:` invariant comment.

pub mod alloc;
#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod windows;

use std::io;
use std::process::{Child, Command};

/// Process exit code emitted immediately via `_exit(42)` / `ExitProcess(42)` when the
/// worker's [`alloc::CountingAlloc`] exceeds its configured RAM budget.
pub const MEMORY_LIMIT_EXIT_CODE: i32 = 42;

/// OS-managed isolation guard attached to a spawned `mathrix worker` child process.
///
/// On Windows, wraps a Win32 Job Object configured with `KILL_ON_JOB_CLOSE` and
/// `PROCESS_MEMORY` limits so orphan workers can never outlive the supervisor.
/// On Unix, tracks the child PID for `SIGKILL` escalation and RSS monitoring.
#[derive(Debug)]
pub struct ProcessGuard {
    #[cfg(windows)]
    inner: windows::JobGuard,
    #[cfg(unix)]
    inner: unix::UnixGuard,
}

impl ProcessGuard {
    /// Applies any pre-spawn OS limits (such as Linux `RLIMIT_AS`) to `cmd`.
    pub fn configure_command(cmd: &mut Command, mem_limit_mib: u64) {
        #[cfg(windows)]
        {
            let _ = (cmd, mem_limit_mib);
        }
        #[cfg(unix)]
        {
            unix::configure_command(cmd, mem_limit_mib);
        }
    }

    /// Attaches OS-level limits and lifetime tracking to an already-spawned worker child.
    pub fn attach_child(child: &Child, mem_limit_mib: u64) -> io::Result<Self> {
        #[cfg(windows)]
        {
            let inner = windows::JobGuard::attach(child, mem_limit_mib)?;
            Ok(Self { inner })
        }
        #[cfg(unix)]
        {
            let inner = unix::UnixGuard::attach(child);
            let _ = mem_limit_mib;
            Ok(Self { inner })
        }
    }

    /// Marks the child process as already reaped (prevents signaling a recycled PID on Unix).
    pub fn mark_reaped(&mut self) {
        #[cfg(unix)]
        {
            self.inner.mark_reaped();
        }
        #[cfg(windows)]
        {
            let _ = &self.inner;
        }
    }

    /// Immediately terminates the worker process (and any descendants on Windows Job Objects).
    pub fn hard_kill(&mut self, child: &mut Child) -> io::Result<()> {
        #[cfg(windows)]
        {
            self.inner.hard_kill(child)
        }
        #[cfg(unix)]
        {
            self.inner.hard_kill(child)
        }
    }

    /// Reads the worker's current resident set size (RSS) in bytes, if supported on this OS.
    pub fn rss_bytes(&self, child: &Child) -> Option<u64> {
        #[cfg(windows)]
        {
            let _ = &self.inner;
            windows::child_rss_bytes(child)
        }
        #[cfg(unix)]
        {
            let _ = &self.inner;
            unix::child_rss_bytes(child)
        }
    }
}
