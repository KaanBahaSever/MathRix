#![allow(unsafe_code)]

//! Counting global allocator enforcing worker-only RAM budgets without unwinding.
//!
//! `#[global_allocator]` is attached **only in binary crates** (such as `mathrix-cli/src/main.rs`)
//! delegating to [`CountingAlloc`], never in library crates, so unit tests and future GUI
//! binaries never collide on duplicate global allocators (Sprint 1 Contract v1.1 §8.1).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::os::MEMORY_LIMIT_EXIT_CODE;

static ALLOCATED_BYTES: AtomicUsize = AtomicUsize::new(0);
static MEMORY_LIMIT_BYTES: AtomicUsize = AtomicUsize::new(usize::MAX);

/// Global allocator wrapper counting live Rust heap bytes and terminating the worker
/// immediately with exit code `42` when the worker RAM budget is exceeded.
///
/// The limit defaults to `usize::MAX` (inactive) so CLI, MCP, and GUI modes are unaffected
/// until `mathrix worker` explicitly activates [`enable_worker_memory_limit`].
#[derive(Copy, Clone, Debug, Default)]
pub struct CountingAlloc;

/// Activates the strict worker memory ceiling (in bytes) for the current process.
///
/// Must be called ONLY inside `mathrix worker` subprocesses before running user jobs.
pub fn enable_worker_memory_limit(limit_bytes: usize) {
    MEMORY_LIMIT_BYTES.store(limit_bytes, Ordering::Release);
}

/// Returns the currently tracked live heap allocation in bytes.
pub fn current_allocated_bytes() -> usize {
    ALLOCATED_BYTES.load(Ordering::Relaxed)
}

/// Returns the currently configured memory limit in bytes (`usize::MAX` when disabled).
pub fn current_memory_limit_bytes() -> usize {
    MEMORY_LIMIT_BYTES.load(Ordering::Relaxed)
}

#[inline]
fn check_and_add(bytes: usize) {
    let limit = MEMORY_LIMIT_BYTES.load(Ordering::Relaxed);
    let prev = ALLOCATED_BYTES.fetch_add(bytes, Ordering::Relaxed);
    if limit != usize::MAX && prev.saturating_add(bytes) > limit {
        immediate_oom_exit();
    }
}

#[inline]
fn subtract_saturating(bytes: usize) {
    let mut cur = ALLOCATED_BYTES.load(Ordering::Relaxed);
    loop {
        let next = cur.saturating_sub(bytes);
        match ALLOCATED_BYTES.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
}

#[cold]
#[inline(never)]
fn immediate_oom_exit() -> ! {
    #[cfg(windows)]
    {
        // SAFETY: `TerminateProcess(GetCurrentProcess(), code)` asks the Windows kernel to
        // terminate this process immediately without acquiring the loader lock, running `DllMain`,
        // or invoking CRT destructors / heap allocations — matching POSIX `_exit` safely inside a
        // global allocator hook.
        unsafe {
            let cur = windows_sys::Win32::System::Threading::GetCurrentProcess();
            windows_sys::Win32::System::Threading::TerminateProcess(
                cur,
                MEMORY_LIMIT_EXIT_CODE as u32,
            );
        }
        std::process::abort()
    }
    #[cfg(unix)]
    {
        // SAFETY: `libc::_exit` is async-signal-safe and terminates the current process
        // immediately without unwinding, flushing stdio, or invoking heap allocations.
        unsafe {
            libc::_exit(MEMORY_LIMIT_EXIT_CODE);
        }
    }
}

// SAFETY: `CountingAlloc` delegates all actual allocation, deallocation, and reallocation
// directly to `std::alloc::System` with identical `Layout` and pointer invariants, only
// updating relaxed atomic byte counters and exiting immediately via OS exit on OOM.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        check_and_add(layout.size());
        // SAFETY: Forwarded directly to `System::alloc` with the caller's validated `layout`.
        let ptr = unsafe { System.alloc(layout) };
        if ptr.is_null() {
            subtract_saturating(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        check_and_add(layout.size());
        // SAFETY: Forwarded directly to `System::alloc_zeroed` with the caller's `layout`.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if ptr.is_null() {
            subtract_saturating(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller guarantees `ptr` was allocated by `System` with `layout`.
        unsafe { System.dealloc(ptr, layout) };
        subtract_saturating(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old_size = layout.size();
        if new_size > old_size {
            check_and_add(new_size - old_size);
        }
        // SAFETY: Caller guarantees `ptr`, `layout`, and `new_size` satisfy `GlobalAlloc::realloc`.
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if new_ptr.is_null() {
            if new_size > old_size {
                subtract_saturating(new_size - old_size);
            }
        } else if new_size < old_size {
            subtract_saturating(old_size - new_size);
        }
        new_ptr
    }
}
