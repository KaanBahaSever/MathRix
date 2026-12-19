#![allow(unsafe_code)]

//! Windows Named Pipe Live IPC server (`PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`,
//! `FILE_FLAG_OVERLAPPED`, protected current-user SID-only DACL) and `BCryptGenRandom` CSPRNG.
//!
//! Security & deadlock-freedom invariants:
//! - Only endpoints matching `\\.\pipe\mathrix-live-<safe>` or `\\.\pipe\mathrix-ipc-<safe>` are
//!   accepted on both server bind and client connect (`GetFileType == FILE_TYPE_PIPE` verified).
//! - The server creates a single pipe instance with `FILE_FLAG_FIRST_PIPE_INSTANCE` (eliminating
//!   squatting / DACL bypass) and reuses it across clients via `DisconnectNamedPipe` (zero gap).
//! - All pipe I/O (`ConnectNamedPipe`, `ReadFile`, `WriteFile`) runs in `FILE_FLAG_OVERLAPPED`
//!   mode guarded by a manual-reset shutdown event + 5 s per-client I/O timeout + `CancelIoEx`,
//!   so slow/stalled clients can NEVER deadlock `LiveServer::shutdown()` or the GUI thread.

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use mathrix_proto::{LiveResponse, MAX_LIVE_MESSAGE_BYTES};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_TYPE_PIPE, GetFileType,
    PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, OpenProcessToken, ResetEvent, SetEvent,
    WaitForMultipleObjects,
};

use super::{LiveActionHandler, LiveGateHandle, LiveIpcError, process_live_bytes};

const PIPE_BUFFER_BYTES: u32 = 64 * 1024;
const CLIENT_IO_TIMEOUT_MS: u32 = 5_000;

/// Strict validation of a Windows Named Pipe endpoint name so clients can NEVER be tricked into
/// opening regular files, UNC SMB shares, or unrelated local Windows pipes.
pub(super) fn validate_pipe_endpoint(endpoint: &str) -> Result<(), LiveIpcError> {
    let suffix = endpoint
        .strip_prefix(r"\\.\pipe\mathrix-live-")
        .or_else(|| endpoint.strip_prefix(r"\\.\pipe\mathrix-ipc-"))
        .ok_or_else(|| {
            LiveIpcError::Unavailable(format!(
                "invalid Windows Live IPC pipe endpoint `{endpoint}` (must start with \\\\.\\pipe\\mathrix-live- or \\\\.\\pipe\\mathrix-ipc-)"
            ))
        })?;
    if suffix.is_empty()
        || suffix.len() > 128
        || !suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(LiveIpcError::Unavailable(format!(
            "invalid Windows Live IPC pipe suffix in `{endpoint}`"
        )));
    }
    Ok(())
}

/// Fills `buf` with cryptographically strong random bytes from Windows CNG (`BCryptGenRandom`).
pub(super) fn fill_os_random(buf: &mut [u8]) -> Result<(), LiveIpcError> {
    // SAFETY: `BCryptGenRandom` writes at most `buf.len()` bytes into valid mutable memory `buf`
    // using the OS preferred RNG when the algorithm handle is NULL and
    // `BCRYPT_USE_SYSTEM_PREFERRED_RNG` is set.
    let status = unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(LiveIpcError::Rng(format!(
            "BCryptGenRandom failed with NTSTATUS 0x{status:08x}"
        )));
    }
    Ok(())
}

/// RAII wrapper for a Win32 kernel `HANDLE` (process-global, safe to transfer across threads).
struct OwnedHandle(usize);

impl OwnedHandle {
    fn from_raw(handle: HANDLE) -> Result<Self, io::Error> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle as usize))
        }
    }

    const fn raw(&self) -> HANDLE {
        self.0 as HANDLE
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.0 != 0 && (self.0 as HANDLE) != INVALID_HANDLE_VALUE {
            // SAFETY: `self.0` holds a uniquely owned Win32 kernel handle closed exactly once.
            unsafe {
                CloseHandle(self.0 as HANDLE);
            }
            self.0 = 0;
        }
    }
}

/// Thread-safe handle to a manual-reset Win32 shutdown event that immediately wakes any blocked
/// overlapped `ConnectNamedPipe`, `ReadFile`, or `WriteFile`.
pub(super) struct ShutdownHandle {
    event: Arc<OwnedHandle>,
}

impl ShutdownHandle {
    pub(super) fn signal(&self) {
        // SAFETY: `self.event` is a valid manual-reset event handle kept alive by `Arc`.
        unsafe {
            SetEvent(self.event.raw());
        }
    }
}

/// RAII wrapper for a Win32 security descriptor allocated by
/// `ConvertStringSecurityDescriptorToSecurityDescriptorW`.
struct OwnedSecurityDescriptor {
    ptr: PSECURITY_DESCRIPTOR,
}

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `ConvertStringSecurityDescriptorToSecurityDescriptorW`
            // and is freed exactly once with `LocalFree`.
            unsafe {
                LocalFree(self.ptr);
            }
        }
    }
}

fn create_manual_reset_event() -> Result<OwnedHandle, io::Error> {
    // SAFETY: Creates an unnamed manual-reset event initially unsignaled with default security.
    let h = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    OwnedHandle::from_raw(h)
}

/// Builds a protected Windows DACL (`D:P(A;;GA;;;<current-user-sid>)`) granting access strictly
/// to the current user SID and denying all other local/remote users.
fn build_current_user_sd() -> Result<OwnedSecurityDescriptor, LiveIpcError> {
    let mut token_raw: HANDLE = ptr::null_mut();
    // SAFETY: `GetCurrentProcess()` returns a pseudo-handle valid for the lifetime of this process;
    // `OpenProcessToken` initializes `token_raw` on success and `OwnedHandle` closes it on drop.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token_raw) };
    if ok == 0 {
        return Err(LiveIpcError::Io(io::Error::last_os_error()));
    }
    let token = OwnedHandle::from_raw(token_raw)?;

    let mut needed: u32 = 0;
    // SAFETY: First call queries required buffer size into `needed` with NULL output buffer.
    unsafe {
        GetTokenInformation(token.raw(), TokenUser, ptr::null_mut(), 0, &raw mut needed);
    }
    if needed == 0 {
        return Err(LiveIpcError::Io(io::Error::last_os_error()));
    }

    // Use `Vec<u64>` so the buffer is strictly 8-byte aligned for `TOKEN_USER`.
    let words = (needed as usize).div_ceil(std::mem::size_of::<u64>());
    let mut buf = vec![0u64; words.max(1)];
    // SAFETY: `buf` is 8-byte aligned with at least `needed` bytes and `TokenUser` writes
    // `TOKEN_USER` + SID bytes into it.
    let info_ok = unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            buf.as_mut_ptr().cast::<c_void>(),
            needed,
            &raw mut needed,
        )
    };
    drop(token);
    if info_ok == 0 {
        return Err(LiveIpcError::Io(io::Error::last_os_error()));
    }

    // SAFETY: `buf` is 8-byte aligned (`align_of::<u64>() >= align_of::<TOKEN_USER>()`) and was
    // successfully populated by `GetTokenInformation(TokenUser)`.
    let sid_ptr = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    let mut wide_sid: *mut u16 = ptr::null_mut();
    // SAFETY: `sid_ptr` points to a valid Windows SID inside `buf`; `wide_sid` is allocated by
    // Windows and freed via `LocalFree` below.
    let sid_ok = unsafe { ConvertSidToStringSidW(sid_ptr, &raw mut wide_sid) };
    if sid_ok == 0 || wide_sid.is_null() {
        return Err(LiveIpcError::Io(io::Error::last_os_error()));
    }

    // SAFETY: `wide_sid` is a NUL-terminated UTF-16 string allocated by `ConvertSidToStringSidW`.
    let sid_string = unsafe {
        let mut len = 0usize;
        while *wide_sid.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(wide_sid, len);
        let s = String::from_utf16_lossy(slice);
        LocalFree(wide_sid.cast::<c_void>());
        s
    };

    let sddl = format!("D:P(A;;GA;;;{sid_string})\0");
    let wide_sddl: Vec<u16> = sddl.encode_utf16().collect();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `wide_sddl` is a NUL-terminated UTF-16 SDDL string; on success `sd` is owned and
    // freed by `OwnedSecurityDescriptor::drop`.
    let sd_ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide_sddl.as_ptr(),
            SDDL_REVISION_1,
            &raw mut sd,
            ptr::null_mut(),
        )
    };
    if sd_ok == 0 || sd.is_null() {
        return Err(LiveIpcError::Io(io::Error::last_os_error()));
    }
    Ok(OwnedSecurityDescriptor { ptr: sd })
}

fn create_exclusive_pipe(
    wide_name: &[u16],
    sd: &OwnedSecurityDescriptor,
) -> Result<OwnedHandle, io::Error> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.ptr,
        bInheritHandle: 0,
    };
    // SAFETY: `wide_name` is NUL-terminated UTF-16, `sa` points to a valid security descriptor for
    // the duration of the call, `FILE_FLAG_FIRST_PIPE_INSTANCE` guarantees we fail rather than
    // joining an attacker-squatted pipe, `FILE_FLAG_OVERLAPPED` enables cancellable timed I/O,
    // `max_instances = 1` prevents unauthorized extra instances, and `PIPE_REJECT_REMOTE_CLIENTS`
    // blocks all network connections.
    let handle = unsafe {
        CreateNamedPipeW(
            wide_name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            CLIENT_IO_TIMEOUT_MS,
            &raw const sa,
        )
    };
    OwnedHandle::from_raw(handle)
}

/// Waits for an overlapped Win32 I/O operation to complete, canceling it cleanly via `CancelIoEx`
/// and draining `GetOverlappedResult(..., TRUE)` on timeout or shutdown so the kernel NEVER accesses
/// the stack-allocated `OVERLAPPED` or I/O buffer after this function returns.
fn wait_overlapped(
    pipe: HANDLE,
    io_event: HANDLE,
    shutdown_event: HANDLE,
    overlapped: &mut OVERLAPPED,
    timeout_ms: u32,
) -> Result<u32, io::Error> {
    let handles = [io_event, shutdown_event];
    // SAFETY: Both handles in `handles` are valid Win32 event handles owned for the duration of the wait.
    let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) };
    let mut transferred: u32 = 0;
    if wait == WAIT_OBJECT_0 {
        // SAFETY: `overlapped` has completed (`io_event` signaled); query transferred byte count.
        let ok = unsafe { GetOverlappedResult(pipe, overlapped, &raw mut transferred, 0) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        return Ok(transferred);
    }

    // Timeout, shutdown signaled, or wait error: cancel pending I/O and wait for kernel completion
    // before unwinding so `overlapped` and caller buffers cannot be written after return!
    // SAFETY: `pipe` and `overlapped` remain valid until `GetOverlappedResult(..., 1)` returns.
    unsafe {
        CancelIoEx(pipe, overlapped);
        let _ = GetOverlappedResult(pipe, overlapped, &raw mut transferred, 1);
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "live IPC overlapped operation timed out or was cancelled",
    ))
}

fn connect_client_overlapped(
    pipe: HANDLE,
    io_event: HANDLE,
    shutdown_event: HANDLE,
) -> Result<(), io::Error> {
    // SAFETY: `io_event` is a valid manual-reset event handle.
    unsafe {
        ResetEvent(io_event);
    }
    // SAFETY: Zero-initialized `OVERLAPPED` with `hEvent` set is valid per Win32 spec.
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = io_event;

    // SAFETY: `pipe` is an overlapped Named Pipe handle and `ov` lives until wait/cancel completes.
    let ok = unsafe { ConnectNamedPipe(pipe, &raw mut ov) };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: `GetLastError` retrieves the thread-local error from `ConnectNamedPipe`.
    let err = unsafe { GetLastError() };
    if err == ERROR_PIPE_CONNECTED {
        return Ok(());
    }
    if err == ERROR_IO_PENDING {
        wait_overlapped(pipe, io_event, shutdown_event, &mut ov, INFINITE)?;
        return Ok(());
    }
    Err(io::Error::from_raw_os_error(err as i32))
}

fn remaining_ms(deadline: Instant) -> Result<u32, io::Error> {
    let now = Instant::now();
    if now >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "live IPC client I/O deadline exceeded",
        ));
    }
    let rem = deadline.duration_since(now).as_millis();
    Ok(rem.min(u128::from(u32::MAX - 1)).max(1) as u32)
}

fn read_exact_overlapped(
    pipe: HANDLE,
    io_event: HANDLE,
    shutdown_event: HANDLE,
    mut buf: &mut [u8],
    deadline: Instant,
) -> Result<(), io::Error> {
    while !buf.is_empty() {
        let timeout_ms = remaining_ms(deadline)?;
        // SAFETY: `io_event` is a valid manual-reset event handle.
        unsafe {
            ResetEvent(io_event);
        }
        // SAFETY: Zero-initialized `OVERLAPPED` with `hEvent` set is valid per Win32 spec.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = io_event;

        let mut read_bytes: u32 = 0;
        let to_read = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `pipe` is a connected overlapped Named Pipe and `buf` remains live until I/O finishes or cancels.
        let ok = unsafe {
            ReadFile(
                pipe,
                buf.as_mut_ptr(),
                to_read,
                &raw mut read_bytes,
                &raw mut ov,
            )
        };
        let n = if ok != 0 {
            read_bytes
        } else {
            // SAFETY: Retrieves thread-local error from `ReadFile`.
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                wait_overlapped(pipe, io_event, shutdown_event, &mut ov, timeout_ms)?
            } else {
                return Err(io::Error::from_raw_os_error(err as i32));
            }
        };
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "pipe client disconnected before completing request",
            ));
        }
        buf = &mut buf[n as usize..];
    }
    Ok(())
}

fn write_all_overlapped(
    pipe: HANDLE,
    io_event: HANDLE,
    shutdown_event: HANDLE,
    mut buf: &[u8],
    deadline: Instant,
) -> Result<(), io::Error> {
    while !buf.is_empty() {
        let timeout_ms = remaining_ms(deadline)?;
        // SAFETY: `io_event` is a valid manual-reset event handle.
        unsafe {
            ResetEvent(io_event);
        }
        // SAFETY: Zero-initialized `OVERLAPPED` with `hEvent` set is valid per Win32 spec.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = io_event;

        let mut written: u32 = 0;
        let to_write = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `pipe` is a connected overlapped Named Pipe and `buf` remains live until I/O finishes or cancels.
        let ok = unsafe { WriteFile(pipe, buf.as_ptr(), to_write, &raw mut written, &raw mut ov) };
        let n = if ok != 0 {
            written
        } else {
            // SAFETY: Retrieves thread-local error from `WriteFile`.
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                wait_overlapped(pipe, io_event, shutdown_event, &mut ov, timeout_ms)?
            } else {
                return Err(io::Error::from_raw_os_error(err as i32));
            }
        };
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "pipe write made zero progress",
            ));
        }
        buf = &buf[n as usize..];
    }
    Ok(())
}

fn handle_client(
    pipe: HANDLE,
    io_event: HANDLE,
    shutdown_event: HANDLE,
    gate: &LiveGateHandle,
    handler: &LiveActionHandler,
) {
    let deadline = Instant::now() + Duration::from_millis(u64::from(CLIENT_IO_TIMEOUT_MS));
    let mut len_buf = [0u8; 4];
    if read_exact_overlapped(pipe, io_event, shutdown_event, &mut len_buf, deadline).is_err() {
        return;
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_LIVE_MESSAGE_BYTES {
        let err_resp = LiveResponse::err(format!("invalid LiveRequest frame length: {len} bytes"));
        if let Ok(bytes) = serde_json::to_vec(&err_resp) {
            let resp_len = (bytes.len() as u32).to_le_bytes();
            let _ = write_all_overlapped(pipe, io_event, shutdown_event, &resp_len, deadline);
            let _ = write_all_overlapped(pipe, io_event, shutdown_event, &bytes, deadline);
        }
        return;
    }
    let mut req_bytes = vec![0u8; len];
    if read_exact_overlapped(pipe, io_event, shutdown_event, &mut req_bytes, deadline).is_err() {
        return;
    }
    let mut resp_bytes = process_live_bytes(&req_bytes, gate, handler);
    if resp_bytes.len() > MAX_LIVE_MESSAGE_BYTES {
        let err_resp = LiveResponse::err("live IPC response exceeded maximum allowed frame size");
        resp_bytes = serde_json::to_vec(&err_resp).unwrap_or_default();
    }
    if !resp_bytes.is_empty() && resp_bytes.len() <= MAX_LIVE_MESSAGE_BYTES {
        let resp_len = (resp_bytes.len() as u32).to_le_bytes();
        if write_all_overlapped(pipe, io_event, shutdown_event, &resp_len, deadline).is_ok()
            && write_all_overlapped(pipe, io_event, shutdown_event, &resp_bytes, deadline).is_ok()
        {
            // Wait (bounded by `deadline` & `shutdown_event`) for the client to consume the
            // response and close its pipe handle (`ERROR_BROKEN_PIPE` / EOF) before calling
            // `DisconnectNamedPipe` — avoids discarding unread kernel-buffered bytes without
            // ever blocking indefinitely like synchronous `FlushFileBuffers`.
            let mut drain_byte = [0u8; 1];
            let _ =
                read_exact_overlapped(pipe, io_event, shutdown_event, &mut drain_byte, deadline);
        }
    }
}

pub(super) fn start_server(
    endpoint: &str,
    gate: LiveGateHandle,
    shutdown: Arc<AtomicBool>,
    handler: LiveActionHandler,
) -> Result<(JoinHandle<()>, ShutdownHandle), LiveIpcError> {
    validate_pipe_endpoint(endpoint)?;
    let wide_name: Vec<u16> = endpoint.encode_utf16().chain(std::iter::once(0)).collect();

    // Synchronously construct protected current-user SID DACL, bind the exclusive pipe instance
    // with `FILE_FLAG_FIRST_PIPE_INSTANCE`, and allocate overlapped I/O + shutdown events before
    // returning so callers can connect immediately with zero startup race or handle leaks.
    let sd = build_current_user_sd()?;
    let pipe = create_exclusive_pipe(&wide_name, &sd)?;
    drop(sd);
    let io_event = create_manual_reset_event()?;
    let shutdown_event = Arc::new(create_manual_reset_event()?);
    let shutdown_event_worker = Arc::clone(&shutdown_event);

    let join = thread::Builder::new()
        .name("mathrix-live-ipc".to_owned())
        .spawn(move || {
            // Keep `pipe` open and reuse it across clients via `DisconnectNamedPipe` so there is
            // NEVER a zero-instance gap where another process could squat the pipe name.
            while !shutdown.load(Ordering::Acquire) {
                let connected = connect_client_overlapped(
                    pipe.raw(),
                    io_event.raw(),
                    shutdown_event_worker.raw(),
                );
                if connected.is_ok() && !shutdown.load(Ordering::Acquire) {
                    handle_client(
                        pipe.raw(),
                        io_event.raw(),
                        shutdown_event_worker.raw(),
                        &gate,
                        &handler,
                    );
                }
                // SAFETY: `pipe` is a valid Named Pipe handle; disconnecting readies it for the
                // next `ConnectNamedPipe` call without closing the exclusive instance.
                unsafe {
                    DisconnectNamedPipe(pipe.raw());
                }
            }
            // `pipe` and `io_event` drop cleanly here via RAII `OwnedHandle`.
        })?;

    Ok((
        join,
        ShutdownHandle {
            event: shutdown_event,
        },
    ))
}

pub(super) fn send_request(endpoint: &str, payload: &[u8]) -> Result<Vec<u8>, LiveIpcError> {
    send_request_with_timeout(endpoint, payload, CLIENT_IO_TIMEOUT_MS)
}

pub(super) fn send_request_with_timeout(
    endpoint: &str,
    payload: &[u8],
    timeout_ms: u32,
) -> Result<Vec<u8>, LiveIpcError> {
    validate_pipe_endpoint(endpoint)?;
    if payload.is_empty() || payload.len() > MAX_LIVE_MESSAGE_BYTES {
        return Err(LiveIpcError::InvalidFrameLength(payload.len()));
    }
    let connect_deadline = Instant::now() + Duration::from_millis(1_000.min(u64::from(timeout_ms)));
    let pipe = loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .open(endpoint)
        {
            Ok(file) => break file,
            Err(err) => {
                let raw = err.raw_os_error().map(|c| c as u32);
                if (raw == Some(ERROR_PIPE_BUSY) || raw == Some(ERROR_BROKEN_PIPE))
                    && Instant::now() < connect_deadline
                {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                return Err(LiveIpcError::Unavailable(format!("{endpoint}: {err}")));
            }
        }
    };

    let raw_handle = pipe.as_raw_handle() as HANDLE;
    // Defense-in-depth: confirm the opened OS object is strictly a Named Pipe (`FILE_TYPE_PIPE`)
    // before writing any request bytes or session token.
    // SAFETY: `raw_handle` is a valid open Win32 handle owned by `pipe`.
    let file_type = unsafe { GetFileType(raw_handle) };
    if file_type != FILE_TYPE_PIPE {
        return Err(LiveIpcError::Unavailable(format!(
            "refusing to write to non-pipe handle at `{endpoint}`"
        )));
    }

    // Overlapped client I/O bounded by `timeout_ms` + `CancelIoEx` so a stalled Live IPC server
    // can NEVER hang an MCP client indefinitely.
    let io_event = create_manual_reset_event()?;
    let cancel_event = create_manual_reset_event()?;
    let io_deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms.max(1)));

    let req_len = (payload.len() as u32).to_le_bytes();
    write_all_overlapped(
        raw_handle,
        io_event.raw(),
        cancel_event.raw(),
        &req_len,
        io_deadline,
    )?;
    write_all_overlapped(
        raw_handle,
        io_event.raw(),
        cancel_event.raw(),
        payload,
        io_deadline,
    )?;

    let mut resp_len_buf = [0u8; 4];
    read_exact_overlapped(
        raw_handle,
        io_event.raw(),
        cancel_event.raw(),
        &mut resp_len_buf,
        io_deadline,
    )?;
    let resp_len = u32::from_le_bytes(resp_len_buf) as usize;
    if resp_len == 0 || resp_len > MAX_LIVE_MESSAGE_BYTES {
        return Err(LiveIpcError::InvalidFrameLength(resp_len));
    }
    let mut resp_buf = vec![0u8; resp_len];
    read_exact_overlapped(
        raw_handle,
        io_event.raw(),
        cancel_event.raw(),
        &mut resp_buf,
        io_deadline,
    )?;
    Ok(resp_buf)
}
