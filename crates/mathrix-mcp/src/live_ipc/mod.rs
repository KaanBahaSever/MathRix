//! Cross-platform opt-in Live GPUI IPC Gate and client transport (`04-external-ai-mcp-ipc.md §4`).
//!
//! Security model:
//! - Starts **OFF by default** (`LiveGateConfig::default().enabled == false`, all scopes `false`).
//! - Uses OS-enforced local-only endpoints:
//!   - Windows: Named Pipe `\\.\pipe\mathrix-live-<pid>-<rand>` with `PIPE_REJECT_REMOTE_CLIENTS`,
//!     `FILE_FLAG_FIRST_PIPE_INSTANCE`, `FILE_FLAG_OVERLAPPED`, and a protected
//!     current-user-SID-only DACL.
//!   - macOS / Linux: Unix Domain Socket (`0600`) inside a user-owned `0700` directory.
//! - Every request carries a 256-bit (64-hex-char) OS-CSPRNG token verified in constant time
//!   ([`constant_time_eq`]).
//! - Granular scopes (`read_worksheet`, `append_cell`, `render_plot_scene`) are checked on every
//!   request. Deleting or mutating user cells is unrepresentable in [`LiveAction`].

#[cfg(unix)]
#[forbid(unsafe_code)]
mod unix;
#[cfg(windows)]
mod windows;

use std::hint::black_box;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use mathrix_proto::{
    LIVE_PROTOCOL_VERSION, LiveAction, LiveRequest, LiveResponse, LiveScope, MAX_LIVE_MESSAGE_BYTES,
};
use thiserror::Error;

/// Errors returned by the Live IPC server or client.
#[derive(Debug, Error)]
pub enum LiveIpcError {
    /// Underlying OS I/O error.
    #[error("live IPC I/O error: {0}")]
    Io(#[from] io::Error),
    /// JSON serialization or deserialization error.
    #[error("live IPC JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Frame exceeds [`MAX_LIVE_MESSAGE_BYTES`] or is empty.
    #[error("live IPC frame length invalid: {0} bytes")]
    InvalidFrameLength(usize),
    /// OS CSPRNG failed while generating a 256-bit session token.
    #[error("failed to generate CSPRNG session token: {0}")]
    Rng(String),
    /// Endpoint is unavailable, invalid, or no live MathRix window is listening.
    #[error("live IPC endpoint unavailable: {0}")]
    Unavailable(String),
}

/// Constant-time byte slice equality check used to verify 256-bit Live IPC session tokens.
///
/// Uses `std::hint::black_box` to prevent LLVM from short-circuiting the byte-by-byte XOR loop.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff = black_box(diff | black_box(x ^ y));
    }
    black_box(diff) == 0
}

/// Generates a fresh 256-bit cryptographically random session token encoded as 64 lowercase hex
/// characters using the operating system's CSPRNG (`BCryptGenRandom` on Windows, `/dev/urandom`
/// on Unix).
pub fn generate_session_token() -> Result<String, LiveIpcError> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut bytes = [0u8; 32];
    #[cfg(windows)]
    windows::fill_os_random(&mut bytes)?;
    #[cfg(unix)]
    unix::fill_os_random(&mut bytes)?;

    let mut out = String::with_capacity(64);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    Ok(out)
}

/// Returns a fresh unpredictable OS-specific local Live IPC endpoint for the current process.
pub fn default_live_endpoint() -> String {
    let pid = std::process::id();
    let suffix =
        generate_session_token().map_or_else(|_| "000000000000".to_owned(), |t| t[..12].to_owned());
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\mathrix-live-{pid}-{suffix}")
    }
    #[cfg(unix)]
    {
        if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR")
            && !dir.trim().is_empty()
        {
            return format!("{dir}/mathrix-live-{pid}/ipc-{suffix}.sock");
        }
        format!("/tmp/mathrix-live-{pid}-{suffix}/ipc.sock")
    }
}

/// Live IPC permission gate configuration (OFF and all scopes disabled by default!).
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveGateConfig {
    /// Master opt-in switch (`false` by default — must be explicitly enabled by the user).
    pub enabled: bool,
    /// Allow read-only inspection of worksheet cells (`false` by default).
    pub read_worksheet: bool,
    /// Allow appending new `[AI]`-badged cells (`false` by default; never modifies/deletes user cells).
    pub append_cell: bool,
    /// Allow rendering typed 2D / `Polar2D` scenes in the right plot drawer (`false` by default).
    pub render_plot_scene: bool,
    /// Active 256-bit (64-hex-char) session token.
    pub token: String,
    /// Local endpoint path (`\\.\pipe\mathrix-live-...` on Windows, Unix socket path on POSIX).
    pub endpoint: String,
    /// Name of the most recently authorized client (for the top-bar active pill).
    pub last_client: Option<String>,
}

impl Default for LiveGateConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            read_worksheet: false,
            append_cell: false,
            render_plot_scene: false,
            token: String::new(),
            endpoint: default_live_endpoint(),
            last_client: None,
        }
    }
}

impl LiveGateConfig {
    /// Returns `true` iff `scope` is currently permitted.
    pub const fn allows_scope(&self, scope: LiveScope) -> bool {
        match scope {
            LiveScope::ReadWorksheet => self.read_worksheet,
            LiveScope::AppendCell => self.append_cell,
            LiveScope::RenderPlotScene => self.render_plot_scene,
        }
    }
}

/// Thread-safe handle controlling the active [`LiveServer`] gate from the GPUI thread.
#[derive(Clone, Debug)]
pub struct LiveGateHandle {
    state: Arc<Mutex<LiveGateConfig>>,
}

impl LiveGateHandle {
    /// Creates a new handle wrapping `config`.
    pub fn new(config: LiveGateConfig) -> Self {
        Self {
            state: Arc::new(Mutex::new(config)),
        }
    }

    /// Returns a cloned snapshot of the current gate configuration.
    pub fn snapshot(&self) -> LiveGateConfig {
        self.state
            .lock()
            .map_or_else(|e| e.into_inner().clone(), |g| g.clone())
    }

    /// Updates the master opt-in switch.
    pub fn set_enabled(&self, enabled: bool) {
        if let Ok(mut g) = self.state.lock() {
            g.enabled = enabled;
            if !enabled {
                g.last_client = None;
            }
        }
    }

    /// Updates a single granular scope switch.
    pub fn set_scope(&self, scope: LiveScope, allowed: bool) {
        if let Ok(mut g) = self.state.lock() {
            match scope {
                LiveScope::ReadWorksheet => g.read_worksheet = allowed,
                LiveScope::AppendCell => g.append_cell = allowed,
                LiveScope::RenderPlotScene => g.render_plot_scene = allowed,
            }
        }
    }

    /// Replaces the active session token with a fresh 256-bit token and returns it.
    pub fn rotate_token(&self) -> Result<String, LiveIpcError> {
        let token = generate_session_token()?;
        if let Ok(mut g) = self.state.lock() {
            g.token.clone_from(&token);
        }
        Ok(token)
    }

    /// Authorizes `req` against master switch, protocol version, constant-time 256-bit token
    /// check, and granular scope before allowing handler dispatch.
    pub(crate) fn authorize(&self, req: &LiveRequest) -> Result<(), Box<LiveResponse>> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| Box::new(LiveResponse::err("live IPC gate lock poisoned")))?;
        if !req.protocol_version.starts_with("1.") {
            return Err(Box::new(LiveResponse::err(format!(
                "unsupported Live IPC protocol_version `{}` (expected 1.x)",
                req.protocol_version
            ))));
        }
        if !guard.enabled {
            return Err(Box::new(LiveResponse::denied(
                "Live AI connection is disabled by the user",
            )));
        }
        // Require a full 256-bit (64 hex chars) token.
        if guard.token.len() < 64
            || !guard.token.bytes().all(|b| b.is_ascii_hexdigit())
            || !constant_time_eq(req.token.as_bytes(), guard.token.as_bytes())
        {
            return Err(Box::new(LiveResponse::denied(
                "invalid Live AI session token",
            )));
        }
        let scope = req.payload.required_scope();
        if !guard.allows_scope(scope) {
            return Err(Box::new(LiveResponse::denied(format!(
                "Live AI permission scope `{scope:?}` is disabled by the user"
            ))));
        }
        if !req.client_name.trim().is_empty() {
            guard.last_client = Some(req.client_name.trim().to_owned());
        } else if guard.last_client.is_none() {
            guard.last_client = Some("MCP client".to_owned());
        }
        Ok(())
    }
}

/// Callback invoked by [`LiveServer`] strictly after authentication and scope authorization pass.
pub type LiveActionHandler = Arc<dyn Fn(LiveAction, &str) -> LiveResponse + Send + Sync>;

/// Running local Live IPC listener server (Named Pipe on Windows, Unix socket `0600` on POSIX).
pub struct LiveServer {
    endpoint: String,
    gate: LiveGateHandle,
    shutdown: Arc<AtomicBool>,
    #[cfg(windows)]
    shutdown_handle: Option<windows::ShutdownHandle>,
    #[cfg(unix)]
    shutdown_handle: Option<unix::ShutdownHandle>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for LiveServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveServer")
            .field("endpoint", &self.endpoint)
            .field("running", &!self.shutdown.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}

impl LiveServer {
    /// Starts a local Live IPC server bound to `config.endpoint`.
    ///
    /// If `config.token` is empty, a fresh 256-bit OS-CSPRNG token is generated automatically.
    pub fn start(
        mut config: LiveGateConfig,
        handler: LiveActionHandler,
    ) -> Result<Self, LiveIpcError> {
        if config.token.is_empty() {
            config.token = generate_session_token()?;
        }
        let endpoint = config.endpoint.clone();
        let gate = LiveGateHandle::new(config);
        let shutdown = Arc::new(AtomicBool::new(false));

        #[cfg(windows)]
        let (handle, shutdown_handle) =
            windows::start_server(&endpoint, gate.clone(), Arc::clone(&shutdown), handler)?;
        #[cfg(unix)]
        let (handle, shutdown_handle) = unix::start_server(
            endpoint.clone(),
            gate.clone(),
            Arc::clone(&shutdown),
            handler,
        )?;

        Ok(Self {
            endpoint,
            gate,
            shutdown,
            shutdown_handle: Some(shutdown_handle),
            thread: Some(handle),
        })
    }

    /// Returns the local endpoint string (`\\.\pipe\...` or `.sock` path).
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Returns the thread-safe [`LiveGateHandle`] controlling permissions and token state.
    pub fn gate(&self) -> &LiveGateHandle {
        &self.gate
    }

    /// Signals the listener thread to stop without blocking (safe to invoke on a UI thread before
    /// handing `self` to a background executor to finish joining).
    pub fn request_shutdown(&mut self) {
        if !self.shutdown.swap(true, Ordering::AcqRel)
            && let Some(handle) = &self.shutdown_handle
        {
            handle.signal();
        }
    }

    /// Gracefully stops the listener thread and cleans up OS endpoint resources.
    pub fn shutdown(&mut self) {
        self.request_shutdown();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.shutdown_handle = None;
    }
}

impl Drop for LiveServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Sends a single authenticated [`LiveRequest`] to a local Live IPC `endpoint` and decodes the
/// [`LiveResponse`].
pub fn send_live_request(
    endpoint: &str,
    request: &LiveRequest,
) -> Result<LiveResponse, LiveIpcError> {
    let payload = serde_json::to_vec(request)?;
    if payload.is_empty() || payload.len() > MAX_LIVE_MESSAGE_BYTES {
        return Err(LiveIpcError::InvalidFrameLength(payload.len()));
    }
    #[cfg(windows)]
    let raw_resp = windows::send_request(endpoint, &payload)?;
    #[cfg(unix)]
    let raw_resp = unix::send_request(endpoint, &payload)?;
    let resp: LiveResponse = serde_json::from_slice(&raw_resp)?;
    Ok(resp)
}

/// Evaluates raw request JSON bytes through `gate` and `handler`, returning response JSON bytes.
pub(crate) fn process_live_bytes(
    raw: &[u8],
    gate: &LiveGateHandle,
    handler: &LiveActionHandler,
) -> Vec<u8> {
    let resp = match serde_json::from_slice::<LiveRequest>(raw) {
        Ok(req) => match gate.authorize(&req) {
            Ok(()) => {
                let mut out = handler(req.payload, &req.client_name);
                if out.protocol_version.is_empty() {
                    LIVE_PROTOCOL_VERSION.clone_into(&mut out.protocol_version);
                }
                out
            }
            Err(denied) => *denied,
        },
        Err(e) => LiveResponse::err(format!("malformed LiveRequest JSON: {e}")),
    };
    serde_json::to_vec(&resp).unwrap_or_else(|_| {
        b"{\"protocol_version\":\"1.0\",\"applied\":false,\"error\":\"serialization failure\"}"
            .to_vec()
    })
}

/// Writes a 4-byte little-endian length-prefixed frame.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn write_len_prefixed<W: Write>(w: &mut W, payload: &[u8]) -> Result<(), LiveIpcError> {
    if payload.is_empty() || payload.len() > MAX_LIVE_MESSAGE_BYTES {
        return Err(LiveIpcError::InvalidFrameLength(payload.len()));
    }
    let len = payload.len() as u32;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(payload)?;
    w.flush()?;
    Ok(())
}

/// Reads a 4-byte little-endian length-prefixed frame bounded by [`MAX_LIVE_MESSAGE_BYTES`].
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn read_len_prefixed<R: Read>(r: &mut R) -> Result<Vec<u8>, LiveIpcError> {
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_LIVE_MESSAGE_BYTES {
        return Err(LiveIpcError::InvalidFrameLength(len));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use mathrix_proto::{PlotConfigDto, SceneKind};

    use super::*;

    #[test]
    fn constant_time_eq_and_256_bit_token_generation() {
        assert!(constant_time_eq(b"abcdef", b"abcdef"));
        assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
        assert!(!constant_time_eq(b"abcdef", b"abcde"));

        let t1 = generate_session_token().expect("csprng token 1");
        let t2 = generate_session_token().expect("csprng token 2");
        assert_eq!(t1.len(), 64);
        assert_eq!(t2.len(), 64);
        assert!(t1.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(t1, t2);

        // Default LiveGateConfig is strictly OFF with all scopes disabled.
        let def = LiveGateConfig::default();
        assert!(!def.enabled);
        assert!(!def.read_worksheet);
        assert!(!def.append_cell);
        assert!(!def.render_plot_scene);
    }

    #[cfg(windows)]
    #[test]
    fn windows_pipe_endpoint_validation_blocks_files_and_unc_ssrf() {
        assert!(windows::validate_pipe_endpoint(r"\\.\pipe\mathrix-live-1234-abcd").is_ok());
        assert!(windows::validate_pipe_endpoint(r"\\.\pipe\mathrix-ipc-test_1").is_ok());
        assert!(windows::validate_pipe_endpoint(r"C:\Users\victim\Documents\secret.docx").is_err());
        assert!(windows::validate_pipe_endpoint(r"\\attacker.tld\pipe\mathrix-live-1").is_err());
        assert!(windows::validate_pipe_endpoint(r"\\.\pipe\docker_engine").is_err());
        assert!(windows::validate_pipe_endpoint(r"\\.\pipe\mathrix-live-..\evil").is_err());
    }

    #[test]
    fn live_ipc_enforces_opt_in_token_and_scopes_end_to_end() {
        let token = generate_session_token().unwrap();
        let unique = format!("mathrix-live-test-{}-{}", std::process::id(), &token[..12]);
        #[cfg(windows)]
        let endpoint = format!(r"\\.\pipe\{unique}");
        #[cfg(unix)]
        let endpoint = format!("/tmp/{unique}/ipc.sock");

        let config = LiveGateConfig {
            enabled: false, // Starts OFF by default!
            read_worksheet: true,
            append_cell: true,
            render_plot_scene: true,
            token: token.clone(),
            endpoint: endpoint.clone(),
            last_client: None,
        };

        let handler: LiveActionHandler = Arc::new(|action, _client| match action {
            LiveAction::ReadWorksheet => LiveResponse {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                applied: true,
                cells: Some(Vec::new()),
                ..LiveResponse::default()
            },
            LiveAction::AppendCell { input_code } => LiveResponse {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                applied: true,
                cell_id: Some(format!("cell:{input_code}")),
                ..LiveResponse::default()
            },
            LiveAction::RenderPlotScene { config } => LiveResponse {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                applied: true,
                scene_id: Some(format!("{:?}:{}", config.kind, config.expr)),
                ..LiveResponse::default()
            },
        });

        let mut server = LiveServer::start(config, handler).expect("start live server");

        // 1. Disabled by default -> permission denied even with right token!
        let r_off = send_live_request(
            &endpoint,
            &LiveRequest {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                token: token.clone(),
                client_name: "audit-agent".to_owned(),
                payload: LiveAction::AppendCell {
                    input_code: "x^2 + 1".to_owned(),
                },
            },
        )
        .expect("ipc response when disabled");
        assert!(!r_off.applied);
        assert!(r_off.permission_denied_reason.is_some());

        // 2. Enable gate, send WRONG token -> permission denied!
        server.gate().set_enabled(true);
        let r_bad_tok = send_live_request(
            &endpoint,
            &LiveRequest {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                token: "0".repeat(64),
                client_name: "audit-agent".to_owned(),
                payload: LiveAction::AppendCell {
                    input_code: "x^2 + 1".to_owned(),
                },
            },
        )
        .expect("ipc response on bad token");
        assert!(!r_bad_tok.applied);
        assert!(r_bad_tok.permission_denied_reason.is_some());

        // 3. Valid token + append_cell -> applied!
        let r_ok = send_live_request(
            &endpoint,
            &LiveRequest {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                token: token.clone(),
                client_name: "audit-agent".to_owned(),
                payload: LiveAction::AppendCell {
                    input_code: "sqrt(8)+2".to_owned(),
                },
            },
        )
        .expect("ipc append_cell");
        assert!(r_ok.applied);
        assert_eq!(r_ok.cell_id.as_deref(), Some("cell:sqrt(8)+2"));

        // 4. Valid token + render_plot_scene (Polar2D) -> applied!
        let r_plot = send_live_request(
            &endpoint,
            &LiveRequest {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                token: token.clone(),
                client_name: "audit-agent".to_owned(),
                payload: LiveAction::RenderPlotScene {
                    config: PlotConfigDto {
                        kind: SceneKind::Polar2D,
                        expr: "1 + cos(theta)".to_owned(),
                        ..PlotConfigDto::default()
                    },
                },
            },
        )
        .expect("ipc render_plot_scene");
        assert!(r_plot.applied);
        assert_eq!(r_plot.scene_id.as_deref(), Some("Polar2D:1 + cos(theta)"));

        // 5. Disable `append_cell` scope -> denied while `render_plot_scene` still works!
        server.gate().set_scope(LiveScope::AppendCell, false);
        let r_scope_denied = send_live_request(
            &endpoint,
            &LiveRequest {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                token,
                client_name: "audit-agent".to_owned(),
                payload: LiveAction::AppendCell {
                    input_code: "1+1".to_owned(),
                },
            },
        )
        .expect("ipc scope denied");
        assert!(!r_scope_denied.applied);
        assert!(r_scope_denied.permission_denied_reason.is_some());

        server.shutdown();
    }

    #[cfg(windows)]
    #[test]
    fn windows_live_server_shutdown_does_not_deadlock_on_stalled_client() {
        use std::fs::OpenOptions;
        use std::time::{Duration, Instant};

        let token = generate_session_token().unwrap();
        let endpoint = format!(
            r"\\.\pipe\mathrix-live-stall-{}-{}",
            std::process::id(),
            &token[..12]
        );
        let config = LiveGateConfig {
            enabled: true,
            read_worksheet: true,
            append_cell: false,
            render_plot_scene: false,
            token,
            endpoint: endpoint.clone(),
            last_client: None,
        };
        let handler: LiveActionHandler = Arc::new(|_, _| LiveResponse::default());
        let mut server = LiveServer::start(config, handler).expect("start server");

        // Open a client pipe handle and intentionally write ZERO bytes (stalled client!).
        let _stalled = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&endpoint)
            .expect("open stalled client");
        std::thread::sleep(Duration::from_millis(30));

        // Shutdown MUST complete promptly (< 1 s) via overlapped shutdown event + CancelIoEx!
        let start = Instant::now();
        server.shutdown();
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "LiveServer::shutdown stalled on hanging client: {:?}",
            start.elapsed()
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_live_client_times_out_on_stalled_server() {
        use std::time::{Duration, Instant};

        let token = generate_session_token().unwrap();
        let endpoint = format!(
            r"\\.\pipe\mathrix-live-client-to-{}-{}",
            std::process::id(),
            &token[..12]
        );
        let config = LiveGateConfig {
            enabled: true,
            read_worksheet: true,
            append_cell: false,
            render_plot_scene: false,
            token: token.clone(),
            endpoint: endpoint.clone(),
            last_client: None,
        };
        // Server handler intentionally sleeps 600 ms while client enforces a 120 ms overlapped deadline.
        let handler: LiveActionHandler = Arc::new(|_, _| {
            std::thread::sleep(Duration::from_millis(600));
            LiveResponse::default()
        });
        let mut server = LiveServer::start(config, handler).expect("start slow server");
        let req = LiveRequest {
            protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
            token,
            client_name: "timeout-test".to_owned(),
            payload: LiveAction::ReadWorksheet,
        };
        let payload = serde_json::to_vec(&req).unwrap();
        let start = Instant::now();
        let res = windows::send_request_with_timeout(&endpoint, &payload, 120);
        let elapsed = start.elapsed();
        assert!(
            matches!(res, Err(LiveIpcError::Io(ref e)) if e.kind() == io::ErrorKind::TimedOut),
            "expected TimedOut from overlapped client I/O, got {res:?}"
        );
        assert!(
            elapsed < Duration::from_millis(500),
            "client I/O should time out promptly, elapsed={elapsed:?}"
        );
        server.shutdown();
    }
}
