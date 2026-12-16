#![allow(unsafe_code)]

//! Windows Job Object isolation (`KILL_ON_JOB_CLOSE` + `PROCESS_MEMORY`) and RSS polling.

use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::AsRawHandle;
use std::process::Child;
use std::ptr::null;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};

/// RAII wrapper around a Win32 Job Object handle assigned to a single worker child.
#[derive(Debug)]
pub struct JobGuard {
    handle: HANDLE,
}

// SAFETY: A Win32 Job Object `HANDLE` is kernel-managed and safe to transfer across threads.
unsafe impl Send for JobGuard {}

impl JobGuard {
    /// Creates an anonymous Job Object with `KILL_ON_JOB_CLOSE` and a per-process memory
    /// ceiling, then assigns `child` to it.
    pub fn attach(child: &Child, mem_limit_mib: u64) -> io::Result<Self> {
        // SAFETY: `CreateJobObjectW(null, null)` creates an anonymous Job Object with default
        // security attributes; returns null on failure, checked immediately below.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let guard = Self { handle };

        // SAFETY: `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` is a plain C POD struct; zeroing all
        // fields is valid before populating `LimitFlags` and `ProcessMemoryLimit`.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        if mem_limit_mib > 0 {
            let limit_bytes =
                usize::try_from(mem_limit_mib.saturating_mul(1024 * 1024)).unwrap_or(usize::MAX);
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            info.ProcessMemoryLimit = limit_bytes;
        }

        // SAFETY: `guard.handle` is a valid Job Object handle and `info` points to an initialized
        // `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` of exact matching byte size.
        let ok = unsafe {
            SetInformationJobObject(
                guard.handle,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }

        let proc_handle: HANDLE = child.as_raw_handle();
        // SAFETY: `guard.handle` is a valid Job Object and `proc_handle` is the live Win32
        // process handle owned by `child`.
        let assigned = unsafe { AssignProcessToJobObject(guard.handle, proc_handle) };
        if assigned == 0 {
            // Note: nested job restrictions on legacy Windows can rarely fail assignment;
            // surface the exact OS error so supervisor can handle cleanly.
            return Err(io::Error::last_os_error());
        }

        Ok(guard)
    }

    /// Terminates every process in the Job Object immediately with exit code `1`.
    pub fn hard_kill(&mut self, child: &mut Child) -> io::Result<()> {
        // SAFETY: `self.handle` is a valid Job Object handle owned by `self`.
        let ok = unsafe { TerminateJobObject(self.handle, 1) };
        if ok == 0 {
            // Fallback to standard child termination if job already terminated.
            let _ = child.kill();
        }
        let _ = child.wait();
        Ok(())
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `self.handle` is uniquely owned by `self` and closed exactly once in `Drop`.
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

/// Queries the worker child's current working set size (RSS) in bytes via `K32GetProcessMemoryInfo`.
pub fn child_rss_bytes(child: &Child) -> Option<u64> {
    let proc_handle: HANDLE = child.as_raw_handle();
    // SAFETY: `PROCESS_MEMORY_COUNTERS` is a C POD struct; zeroing and setting `cb` is required.
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { zeroed() };
    counters.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: `proc_handle` is the live process handle of `child`, and `counters` is valid for
    // `size_of::<PROCESS_MEMORY_COUNTERS>()` bytes.
    let ok = unsafe { K32GetProcessMemoryInfo(proc_handle, &raw mut counters, counters.cb) };
    if ok == 0 {
        None
    } else {
        Some(counters.WorkingSetSize as u64)
    }
}
