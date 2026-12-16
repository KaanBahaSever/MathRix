//! JSON-RPC 2.0 MCP server and cross-platform opt-in Live GPUI IPC bridge (`GPL-3.0-or-later`).
//!
//! Safety boundary:
//! - [`server`] and [`sessions`] enforce `#[forbid(unsafe_code)]`.
//! - Only [`live_ipc`] Windows Named Pipe / CSPRNG FFI uses `unsafe`, with every block documented
//!   by an explicit `// SAFETY:` comment.

pub mod live_ipc;

#[forbid(unsafe_code)]
pub mod server;
#[forbid(unsafe_code)]
pub mod sessions;

pub use live_ipc::{
    LiveGateConfig, LiveGateHandle, LiveIpcError, LiveServer, constant_time_eq,
    default_live_endpoint, generate_session_token, send_live_request,
};
pub use server::{LiveClientConfig, McpConfig, McpServer, serve_stdio};
pub use sessions::{MAX_SESSIONS, SESSION_IDLE_TIMEOUT, SessionManager};
