#![allow(unsafe_code)]

//! Unix isolation (`RLIMIT_AS` on Linux, `SIGKILL` escalation, `/proc` RSS polling).

use std::io;
use std::process::{Child, Command};

/// Unix child-process tracking guard.
#[derive(Debug)]
pub struct UnixGuard {
    pid: u32,
}

/// Configures pre-spawn limits on Unix (sets `RLIMIT_AS` on Linux via `pre_exec`).
pub fn configure_command(cmd: &mut Command, mem_limit_mib: u64) {
    #[cfg(target_os = "linux")]
    if mem_limit_mib > 0 {
        use std::os::unix::process::CommandExt;
        let limit_bytes = mem_limit_mib.saturating_mul(1024 * 1024);
        // SAFETY: `libc::setrlimit` is async-signal-safe and invoked in the child process
        // immediately before `exec`.
        unsafe {
            cmd.pre_exec(move || {
                let rlim = libc::rlimit {
                    rlim_cur: limit_bytes,
                    rlim_max: limit_bytes,
                };
                let rc = libc::setrlimit(libc::RLIMIT_AS, &raw const rlim);
                if rc != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cmd, mem_limit_mib);
    }
}

impl UnixGuard {
    /// Records the spawned child's PID.
    pub fn attach(child: &Child) -> Self {
        Self { pid: child.id() }
    }

    /// Marks the child process as already reaped so [`Self::hard_kill`] will never signal a
    /// potentially recycled PID.
    pub const fn mark_reaped(&mut self) {
        self.pid = 0;
    }

    /// Sends `SIGKILL` directly to the worker process and reaps it.
    pub fn hard_kill(&mut self, child: &mut Child) -> io::Result<()> {
        if child.try_wait().ok().flatten().is_some() {
            self.pid = 0;
            return Ok(());
        }
        if self.pid > 0
            && let Ok(pid) = i32::try_from(self.pid)
        {
            // SAFETY: `self.pid` is the non-zero PID of the child we spawned and just confirmed
            // via `try_wait()` has not yet been reaped.
            let _ = unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        let _ = child.kill();
        let _ = child.wait();
        self.pid = 0;
        Ok(())
    }
}

/// Reads the child's resident set size (RSS) in bytes on Linux via `/proc/<pid>/statm`.
pub fn child_rss_bytes(child: &Child) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string(format!("/proc/{}/statm", child.id())).ok()?;
        let rss_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        // SAFETY: `sysconf(_SC_PAGESIZE)` is a standard POSIX query with no memory hazards.
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page_size <= 0 {
            return None;
        }
        Some(rss_pages.saturating_mul(page_size as u64))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = child;
        None
    }
}
