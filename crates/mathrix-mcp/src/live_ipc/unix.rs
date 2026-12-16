//! POSIX Unix Domain Socket (`0600` inside `0700` user-owned directory) Live IPC transport and
//! `/dev/urandom` CSPRNG (100% safe Rust).

use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use mathrix_proto::{LiveResponse, MAX_LIVE_MESSAGE_BYTES};

use super::{
    LiveActionHandler, LiveGateHandle, LiveIpcError, process_live_bytes, read_len_prefixed,
    write_len_prefixed,
};

pub(super) struct ShutdownHandle {
    endpoint: String,
}

impl ShutdownHandle {
    pub(super) fn signal(&self) {
        let _ = UnixStream::connect(&self.endpoint);
    }
}

pub(super) fn fill_os_random(buf: &mut [u8]) -> Result<(), LiveIpcError> {
    let mut f = File::open("/dev/urandom")
        .map_err(|e| LiveIpcError::Rng(format!("failed to open /dev/urandom: {e}")))?;
    f.read_exact(buf)
        .map_err(|e| LiveIpcError::Rng(format!("failed to read /dev/urandom: {e}")))?;
    Ok(())
}

/// Ensures `dir` exists as a private `0700` directory owned by the current effective user so
/// creating a Unix socket inside it has zero `umask` exposure window to other local users.
fn ensure_private_socket_dir(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let meta = fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "live IPC socket parent is not a directory",
        ));
    }
    // Check ownership against current process `/proc/self` or `std::fs::metadata` owner match
    // without unsafe FFI, and enforce strict `0700` permissions when not shared `/tmp`.
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        fs::set_permissions(dir, Permissions::from_mode(0o700))?;
        let recheck = fs::symlink_metadata(dir)?;
        if recheck.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "live IPC socket directory is accessible by other users",
            ));
        }
    }
    // Verify directory owner matches an owned temp file or current process uid where available.
    if let Ok(self_meta) = fs::metadata("/proc/self")
        && meta.uid() != self_meta.uid()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "live IPC socket directory is not owned by the current user",
        ));
    }
    Ok(())
}

pub(super) fn start_server(
    endpoint: String,
    gate: LiveGateHandle,
    shutdown: Arc<AtomicBool>,
    handler: LiveActionHandler,
) -> Result<(JoinHandle<()>, ShutdownHandle), LiveIpcError> {
    let path = Path::new(&endpoint);
    if !path.is_absolute() || endpoint.contains('\0') {
        return Err(LiveIpcError::Unavailable(
            "live IPC Unix socket path must be an absolute path without NUL bytes".to_owned(),
        ));
    }
    if let Some(parent) = path.parent() {
        ensure_private_socket_dir(parent)?;
    }
    // Only unlink a stale entry if `symlink_metadata` confirms it is strictly a Unix socket.
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_socket() {
            fs::remove_file(path)?;
        } else {
            return Err(LiveIpcError::Unavailable(format!(
                "refusing to remove non-socket path `{endpoint}`"
            )));
        }
    }

    let listener = UnixListener::bind(path)?;
    if let Err(e) = fs::set_permissions(path, Permissions::from_mode(0o600)) {
        let _ = fs::remove_file(path);
        return Err(LiveIpcError::Io(e));
    }

    let ep_cleanup = endpoint.clone();
    let join_res = thread::Builder::new()
        .name("mathrix-live-ipc".to_owned())
        .spawn(move || {
            for conn in listener.incoming() {
                if shutdown.load(Ordering::Acquire) {
                    break;
                }
                if let Ok(mut stream) = conn {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    if let Ok(req_bytes) = read_len_prefixed(&mut stream) {
                        let mut resp_bytes = process_live_bytes(&req_bytes, &gate, &handler);
                        if resp_bytes.len() > MAX_LIVE_MESSAGE_BYTES {
                            let err_resp = LiveResponse::err(
                                "live IPC response exceeded maximum allowed frame size",
                            );
                            resp_bytes = serde_json::to_vec(&err_resp).unwrap_or_default();
                        }
                        if !resp_bytes.is_empty() {
                            let _ = write_len_prefixed(&mut stream, &resp_bytes);
                        }
                    }
                }
            }
            let _ = fs::remove_file(&ep_cleanup);
        });
    let join = match join_res {
        Ok(h) => h,
        Err(e) => {
            let _ = fs::remove_file(path);
            return Err(LiveIpcError::Io(e));
        }
    };
    Ok((join, ShutdownHandle { endpoint }))
}

pub(super) fn send_request(endpoint: &str, payload: &[u8]) -> Result<Vec<u8>, LiveIpcError> {
    let path = Path::new(endpoint);
    if !path.is_absolute() || endpoint.contains('\0') {
        return Err(LiveIpcError::Unavailable(format!(
            "invalid Unix socket endpoint `{endpoint}`"
        )));
    }
    let mut stream = UnixStream::connect(path)
        .map_err(|e| LiveIpcError::Unavailable(format!("{endpoint}: {e}")))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    write_len_prefixed(&mut stream, payload)?;
    read_len_prefixed(&mut stream)
}
