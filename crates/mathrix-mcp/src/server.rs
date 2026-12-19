//! JSON-RPC 2.0 MCP stdio server (`04-external-ai-mcp-ipc.md`).
//!
//! Strictly enforces MathRix's external API invariants:
//! - Default `angle_unit = "rad"`, `domain = "real"`, dot decimal (`.`).
//! - Bounded stdio line reading ([`MAX_MCP_LINE_BYTES`]) preventing OOM `DoS`.
//! - Zero filesystem read/write and zero shell execution surface.
//! - Every calculation runs inside an isolated `mathrix worker` subprocess via MXP1 IPC.
//! - Live canvas requests talk ONLY to the operator-configured `--live-pipe` /
//!   `MATHRIX_LIVE_PIPE` endpoint (never caller-supplied paths) and execute ONLY when the user
//!   explicitly opted in with a valid 256-bit local session token.

use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use mathrix_ir::{AngleMode, CancelToken, DomainMode, EvalContext};
use mathrix_lean::{LeanVerdict, emit_lean4_from_claim, verify_lean4_source};
use mathrix_num::{Integer, Rational};
use mathrix_proof::{Verdict, decide, proof_check};
use mathrix_proto::{
    AngleDto, DomainDto, ErrorDto, ErrorKind, EvalOpts, ExternalEnvelope, GoalDto,
    LIVE_PROTOCOL_VERSION, LangDto, LiveAction, LiveRequest, PlotConfigDto, RequestBody, SceneKind,
    SessionLogDto, StepLevelDto,
};
use mathrix_structures::{MeasureValue, parse_real_set, set_classify};
use mathrix_units::convert_rational;
use mathrix_worker::{Limits, Supervisor, WorkerKind};
use serde_json::{Value, json};

use crate::live_ipc::send_live_request;
use crate::sessions::SessionManager;

/// MCP protocol version advertised during `initialize`.
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Hard upper bound on a single JSON-RPC 2.0 request line over `stdio` (4 `MiB`) to prevent OOM `DoS`.
pub const MAX_MCP_LINE_BYTES: usize = 4 * 1024 * 1024;

const LINE_BUF_SHRINK_THRESHOLD: usize = 64 * 1024;
const MAX_PROOF_CLAIM_BYTES: usize = 4096;
const MAX_PROOF_STEPS: usize = 64;
const MAX_MEASURE_SET_BYTES: usize = 4096;
const MAX_UNITS_VALUE_BYTES: usize = 2048;

enum BoundedExecError {
    Timeout,
    Panicked,
    SpawnFailed(String),
}

fn run_bounded_with_cancel<T, F>(timeout: Duration, f: F) -> Result<T, BoundedExecError>
where
    T: Send + 'static,
    F: FnOnce(CancelToken) -> T + Send + 'static,
{
    let cancel = CancelToken::new();
    let worker_cancel = cancel.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("mathrix-mcp-bound".to_owned())
        .spawn(move || {
            let out = f(worker_cancel);
            let _ = tx.send(out);
        })
        .map_err(|e| BoundedExecError::SpawnFailed(e.to_string()))?;

    match rx.recv_timeout(timeout) {
        Ok(val) => Ok(val),
        Err(RecvTimeoutError::Timeout) => {
            cancel.cancel();
            Err(BoundedExecError::Timeout)
        }
        Err(RecvTimeoutError::Disconnected) => Err(BoundedExecError::Panicked),
    }
}

/// Optional Live GPUI IPC client configuration passed via CLI flags or environment variables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveClientConfig {
    /// Local Named Pipe or Unix Domain Socket path (`--live-pipe` / `MATHRIX_LIVE_PIPE`).
    pub endpoint: Option<String>,
    /// 256-bit hex session token (`--live-token` / `MATHRIX_LIVE_TOKEN`).
    pub token: Option<String>,
    /// Optional client label shown in the top-bar Live AI pill.
    pub client_name: String,
}

impl LiveClientConfig {
    /// Loads defaults from `MATHRIX_LIVE_PIPE` and `MATHRIX_LIVE_TOKEN` environment variables.
    pub fn from_env() -> Self {
        Self {
            endpoint: std::env::var("MATHRIX_LIVE_PIPE")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            token: std::env::var("MATHRIX_LIVE_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            client_name: "mathrix-mcp".to_owned(),
        }
    }
}

/// Configuration for [`McpServer`].
#[derive(Clone, Debug)]
pub struct McpConfig {
    /// Optional override for the `mathrix` binary path spawned as `worker --stdio`.
    /// Defaults to `std::env::current_exe()`.
    pub worker_exe: Option<PathBuf>,
    /// Per-job resource limits enforced on the isolated compute worker.
    pub limits: Limits,
    /// Optional Live GPUI IPC connection details (operator-configured only).
    pub live: LiveClientConfig,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            worker_exe: None,
            limits: Limits {
                mem_mib: 2048,
                timeout: Duration::from_secs(15),
            },
            live: LiveClientConfig::from_env(),
        }
    }
}

/// Stateful JSON-RPC 2.0 MCP server backed by an isolated `mathrix worker` [`Supervisor`].
pub struct McpServer {
    config: McpConfig,
    supervisor: Option<Supervisor>,
    sessions: SessionManager,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("worker_started", &self.supervisor.is_some())
            .field("live_configured", &self.config.live.endpoint.is_some())
            .finish_non_exhaustive()
    }
}

enum BoundedRead {
    Eof,
    Line,
    Overflow,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<BoundedRead> {
    buf.clear();
    let cap_plus_one = (max_bytes as u64).saturating_add(1);
    let n = reader.take(cap_plus_one).read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(BoundedRead::Eof);
    }
    if buf.len() > max_bytes && buf.last() != Some(&b'\n') {
        // Drain the rest of the oversized line without buffering it in RAM.
        loop {
            let chunk = reader.fill_buf()?;
            if chunk.is_empty() {
                break;
            }
            if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
                reader.consume(pos + 1);
                break;
            }
            let len = chunk.len();
            reader.consume(len);
        }
        buf.clear();
        return Ok(BoundedRead::Overflow);
    }
    if buf.len() > max_bytes {
        buf.clear();
        return Ok(BoundedRead::Overflow);
    }
    Ok(BoundedRead::Line)
}

impl McpServer {
    /// Creates a new MCP server with lazy compute-worker initialization.
    pub fn new(config: McpConfig) -> Self {
        Self {
            config,
            supervisor: None,
            sessions: SessionManager::new(),
        }
    }

    /// Serves newline-delimited JSON-RPC 2.0 messages from `reader` and writes responses to
    /// `writer`, enforcing [`MAX_MCP_LINE_BYTES`] per request line.
    pub fn serve_io<R: BufRead, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> io::Result<()> {
        let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
        loop {
            let resp = match read_bounded_line(&mut reader, &mut raw_buf, MAX_MCP_LINE_BYTES)? {
                BoundedRead::Eof => break,
                BoundedRead::Overflow => Some(jsonrpc_error(
                    &Value::Null,
                    -32600,
                    &format!("Invalid Request: line exceeds {MAX_MCP_LINE_BYTES} byte limit"),
                )),
                BoundedRead::Line => match std::str::from_utf8(&raw_buf) {
                    Ok(line) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            self.handle_raw_line(trimmed)
                        }
                    }
                    Err(e) => Some(jsonrpc_error(
                        &Value::Null,
                        -32700,
                        &format!("Parse error: invalid UTF-8 ({e})"),
                    )),
                },
            };

            if raw_buf.capacity() > LINE_BUF_SHRINK_THRESHOLD {
                raw_buf.clear();
                raw_buf.shrink_to(LINE_BUF_SHRINK_THRESHOLD);
            }

            if let Some(resp) = resp {
                let encoded = serde_json::to_string(&resp).map_err(io::Error::other)?;
                writer.write_all(encoded.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
        }
        drop(self.supervisor.take());
        Ok(())
    }

    /// Processes a single JSON-RPC 2.0 request line, returning `None` for valid notifications.
    pub fn handle_raw_line(&mut self, line: &str) -> Option<Value> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(jsonrpc_error(
                    &Value::Null,
                    -32700,
                    &format!("Parse error: {e}"),
                ));
            }
        };

        let Some(obj) = msg.as_object() else {
            return Some(jsonrpc_error(
                &Value::Null,
                -32600,
                "Invalid Request: expected JSON object",
            ));
        };

        let id = obj.get("id").cloned();
        let id_or_null = id.clone().unwrap_or(Value::Null);

        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(jsonrpc_error(
                &id_or_null,
                -32600,
                "Invalid Request: `jsonrpc` must be \"2.0\"",
            ));
        }

        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return Some(jsonrpc_error(
                &id_or_null,
                -32600,
                "Invalid Request: missing string `method`",
            ));
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);

        // Valid JSON-RPC 2.0 notifications omit `id` and MUST NOT receive a response.
        if method == "notifications/initialized" || id.is_none() {
            return None;
        }
        let req_id = id_or_null;

        let response = match method {
            "initialize" => jsonrpc_ok(
                &req_id,
                &json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "mathrix-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            ),
            "ping" => jsonrpc_ok(&req_id, &json!({})),
            "tools/list" => jsonrpc_ok(&req_id, &json!({ "tools": tool_definitions() })),
            "tools/call" => self.handle_tool_call(&req_id, &params),
            other => jsonrpc_error(&req_id, -32601, &format!("Method not found: `{other}`")),
        };
        Some(response)
    }

    fn handle_tool_call(&mut self, req_id: &Value, params: &Value) -> Value {
        let Some(params_obj) = params.as_object() else {
            return jsonrpc_error(req_id, -32602, "Invalid params: expected JSON object");
        };
        let Some(name) = params_obj.get("name").and_then(Value::as_str) else {
            return jsonrpc_error(req_id, -32602, "Invalid params: missing tool `name`");
        };
        let args = match params_obj.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(v) if v.is_object() => v.clone(),
            Some(_) => {
                return jsonrpc_error(
                    req_id,
                    -32602,
                    "Invalid params: `arguments` must be a JSON object",
                );
            }
        };

        let (payload, is_error) = match name {
            "mathrix_evaluate" => self.tool_evaluate(&args),
            "mathrix_solve" => self.tool_solve(&args),
            "mathrix_verify" => self.tool_verify(&args),
            "mathrix_session" => self.tool_session(&args),
            "mathrix_live_canvas" => self.tool_live_canvas(&args),
            "mathrix_units" => tool_units(&args),
            "mathrix_numeric" => self.tool_numeric(&args),
            "mathrix_decide" => tool_decide(&args, self.config.limits.timeout),
            "mathrix_measure" => tool_measure(&args, self.config.limits.timeout),
            unknown => (
                json!({
                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                    "ok": false,
                    "error": {
                        "kind": "unsupported",
                        "message": format!("unknown MathRix MCP tool `{unknown}`")
                    }
                }),
                true,
            ),
        };

        let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());
        jsonrpc_ok(
            req_id,
            &json!({
                "content": [
                    {
                        "type": "text",
                        "text": text
                    }
                ],
                "isError": is_error
            }),
        )
    }

    fn ensure_worker_with_session(
        &mut self,
        session_id: Option<&str>,
    ) -> Result<&mut Supervisor, ErrorDto> {
        let log = match session_id {
            Some(sid) => self.sessions.get(sid).ok_or_else(|| ErrorDto {
                kind: ErrorKind::Domain,
                message: format!("unknown session_id `{sid}`"),
                span: None,
            })?,
            None => SessionLogDto::default(),
        };

        if self.supervisor.is_none() {
            let sup = if let Some(exe) = &self.config.worker_exe {
                Supervisor::start_exe(
                    exe.clone(),
                    WorkerKind::Interactive,
                    self.config.limits,
                    true,
                )
            } else {
                Supervisor::start(WorkerKind::Interactive, self.config.limits)
            }?;
            self.supervisor = Some(sup);
        }
        let sup = self.supervisor.as_mut().expect("supervisor initialized");
        sup.set_session(log)?;
        Ok(sup)
    }

    fn tool_evaluate(&mut self, args: &Value) -> (Value, bool) {
        let Some(expr) = args.get("expr").and_then(Value::as_str) else {
            return envelope_error_value(
                "eval",
                DomainDto::Real,
                AngleDto::Rad,
                ErrorKind::Syntax,
                "missing required string argument `expr`",
            );
        };
        let opts = match parse_eval_opts(args) {
            Ok(o) => o,
            Err(msg) => {
                return envelope_error_value(
                    "eval",
                    DomainDto::Real,
                    AngleDto::Rad,
                    ErrorKind::Syntax,
                    &msg,
                );
            }
        };
        let session_id = args.get("session_id").and_then(Value::as_str);

        let sup = match self.ensure_worker_with_session(session_id) {
            Ok(s) => s,
            Err(err) => {
                let env = ExternalEnvelope::from_error("eval", opts.domain, opts.angle, err);
                return (serde_json::to_value(env).unwrap_or(Value::Null), true);
            }
        };

        let resp = sup.run(
            RequestBody::Eval {
                input: expr.to_owned(),
                opts: opts.clone(),
            },
            None,
        );
        envelope_from_worker("eval", &opts, resp.result)
    }

    fn tool_solve(&mut self, args: &Value) -> (Value, bool) {
        let opts = match parse_eval_opts(args) {
            Ok(o) => o,
            Err(msg) => {
                return envelope_error_value(
                    "solve",
                    DomainDto::Real,
                    AngleDto::Rad,
                    ErrorKind::Syntax,
                    &msg,
                );
            }
        };

        let equation = if let Some(eq) = args.get("equation").and_then(Value::as_str) {
            eq.to_owned()
        } else if let Some(eqs) = args.get("equations") {
            let Some(arr) = eqs.as_array() else {
                return envelope_error_value(
                    "solve",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Syntax,
                    "`equations` must be an array of equation strings",
                );
            };
            if arr.len() != 1 {
                return envelope_error_value(
                    "solve",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Unsupported,
                    "solving systems of multiple equations is not yet supported; pass exactly one equation",
                );
            }
            let Some(eq) = arr[0].as_str() else {
                return envelope_error_value(
                    "solve",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Syntax,
                    "`equations[0]` must be a string",
                );
            };
            eq.to_owned()
        } else {
            return envelope_error_value(
                "solve",
                opts.domain,
                opts.angle,
                ErrorKind::Syntax,
                "missing required argument `equation` (or single-element `equations` array)",
            );
        };

        let var = if let Some(v) = args.get("var").and_then(Value::as_str) {
            v.to_owned()
        } else if let Some(vars) = args.get("vars") {
            let Some(arr) = vars.as_array() else {
                return envelope_error_value(
                    "solve",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Syntax,
                    "`vars` must be an array of variable names",
                );
            };
            if arr.len() > 1 {
                return envelope_error_value(
                    "solve",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Unsupported,
                    "solving for multiple variables simultaneously is not yet supported",
                );
            }
            match arr.first() {
                None => "x".to_owned(),
                Some(v) => match v.as_str() {
                    Some(s) => s.to_owned(),
                    None => {
                        return envelope_error_value(
                            "solve",
                            opts.domain,
                            opts.angle,
                            ErrorKind::Syntax,
                            "`vars[0]` must be a string",
                        );
                    }
                },
            }
        } else {
            "x".to_owned()
        };

        let session_id = args.get("session_id").and_then(Value::as_str);

        let sup = match self.ensure_worker_with_session(session_id) {
            Ok(s) => s,
            Err(err) => {
                let env = ExternalEnvelope::from_error("solve", opts.domain, opts.angle, err);
                return (serde_json::to_value(env).unwrap_or(Value::Null), true);
            }
        };

        let resp = sup.run(
            RequestBody::Solve {
                input: equation,
                var,
                opts: opts.clone(),
            },
            None,
        );
        envelope_from_worker("solve", &opts, resp.result)
    }

    fn tool_verify(&mut self, args: &Value) -> (Value, bool) {
        let opts = match parse_eval_opts(args) {
            Ok(o) => o,
            Err(msg) => {
                return envelope_error_value(
                    "verify",
                    DomainDto::Real,
                    AngleDto::Rad,
                    ErrorKind::Syntax,
                    &msg,
                );
            }
        };
        let kind = args.get("kind").and_then(Value::as_str).unwrap_or("equiv");
        match kind {
            "proof" => return tool_verify_proof(args, &opts, self.config.limits.timeout),
            "lean" => return tool_verify_lean(args),
            "equiv" => {}
            other => {
                return envelope_error_value(
                    "verify",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Syntax,
                    &format!(
                        "unsupported verify `kind` `{other}` (expected `equiv`, `proof`, or `lean`)"
                    ),
                );
            }
        }
        let pair = if let (Some(l), Some(r)) = (
            args.get("lhs").and_then(Value::as_str),
            args.get("rhs").and_then(Value::as_str),
        ) {
            Some((l.to_owned(), r.to_owned()))
        } else if let Some(claim) = args.get("claim").and_then(Value::as_str) {
            claim
                .split_once("==")
                .or_else(|| claim.split_once('='))
                .map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned()))
        } else {
            None
        };
        let Some((lhs, rhs)) = pair else {
            return envelope_error_value(
                "verify",
                opts.domain,
                opts.angle,
                ErrorKind::Syntax,
                "expected `lhs` and `rhs` strings (or `claim` in `\"lhs == rhs\"` form)",
            );
        };
        let session_id = args.get("session_id").and_then(Value::as_str);

        let sup = match self.ensure_worker_with_session(session_id) {
            Ok(s) => s,
            Err(err) => {
                let env = ExternalEnvelope::from_error("verify", opts.domain, opts.angle, err);
                return (serde_json::to_value(env).unwrap_or(Value::Null), true);
            }
        };

        let resp = sup.run(
            RequestBody::Verify {
                lhs,
                rhs,
                opts: opts.clone(),
            },
            None,
        );
        envelope_from_worker("verify", &opts, resp.result)
    }

    fn tool_session(&mut self, args: &Value) -> (Value, bool) {
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return (
                json!({
                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                    "ok": false,
                    "error": { "kind": "syntax", "message": "missing `action`" }
                }),
                true,
            );
        };
        let sid = args.get("session_id").and_then(Value::as_str);

        match action {
            "create" => match self.sessions.create(sid) {
                Ok((id, log)) => (
                    json!({
                        "schema_version": mathrix_proto::SCHEMA_VERSION,
                        "ok": true,
                        "session_id": id,
                        "session_rev": log.session_rev,
                        "definitions": log.definitions,
                        "assumptions": log.assumptions,
                    }),
                    false,
                ),
                Err(msg) => (
                    json!({
                        "schema_version": mathrix_proto::SCHEMA_VERSION,
                        "ok": false,
                        "error": { "kind": "resource_limit", "message": msg }
                    }),
                    true,
                ),
            },
            "define" => {
                let target_sid = sid.unwrap_or("default");
                let Some(name) = args.get("name").and_then(Value::as_str) else {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "error": { "kind": "syntax", "message": "define requires `name`" }
                        }),
                        true,
                    );
                };
                let Some(expr) = args.get("expr").and_then(Value::as_str) else {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "error": { "kind": "syntax", "message": "define requires `expr`" }
                        }),
                        true,
                    );
                };
                match self.sessions.define(target_sid, name, expr) {
                    Ok(log) => (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": true,
                            "session_id": target_sid,
                            "session_rev": log.session_rev,
                            "definitions": log.definitions,
                            "assumptions": log.assumptions,
                        }),
                        false,
                    ),
                    Err(msg) => (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "error": { "kind": "resource_limit", "message": msg }
                        }),
                        true,
                    ),
                }
            }
            "undefine" => {
                let target_sid = sid.unwrap_or("default");
                let Some(name) = args.get("name").and_then(Value::as_str) else {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "error": { "kind": "syntax", "message": "undefine requires `name`" }
                        }),
                        true,
                    );
                };
                match self.sessions.undefine(target_sid, name) {
                    Some(log) => (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": true,
                            "session_id": target_sid,
                            "session_rev": log.session_rev,
                            "definitions": log.definitions,
                            "assumptions": log.assumptions,
                        }),
                        false,
                    ),
                    None => (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "error": { "kind": "domain", "message": format!("unknown session `{target_sid}`") }
                        }),
                        true,
                    ),
                }
            }
            "assume" => {
                let target_sid = sid.unwrap_or("default");
                let Some(assumption) = args.get("assumption").and_then(Value::as_str) else {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "error": { "kind": "syntax", "message": "assume requires `assumption`" }
                        }),
                        true,
                    );
                };
                match self.sessions.assume(target_sid, assumption) {
                    Ok(log) => (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": true,
                            "session_id": target_sid,
                            "session_rev": log.session_rev,
                            "definitions": log.definitions,
                            "assumptions": log.assumptions,
                        }),
                        false,
                    ),
                    Err(msg) => (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "error": { "kind": "resource_limit", "message": msg }
                        }),
                        true,
                    ),
                }
            }
            "reset" => {
                let target_sid = sid.unwrap_or("default");
                match self.sessions.reset(target_sid) {
                    Ok(log) => (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": true,
                            "session_id": target_sid,
                            "session_rev": log.session_rev,
                            "definitions": log.definitions,
                            "assumptions": log.assumptions,
                        }),
                        false,
                    ),
                    Err(msg) => (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "error": { "kind": "resource_limit", "message": msg }
                        }),
                        true,
                    ),
                }
            }
            "close" => {
                let target_sid = sid.unwrap_or("default");
                let closed = self.sessions.close(target_sid);
                (
                    json!({
                        "schema_version": mathrix_proto::SCHEMA_VERSION,
                        "ok": true,
                        "session_id": target_sid,
                        "closed": closed,
                    }),
                    false,
                )
            }
            "list" => {
                let list: Vec<Value> = self
                    .sessions
                    .list()
                    .into_iter()
                    .map(|(id, log)| {
                        json!({
                            "session_id": id,
                            "session_rev": log.session_rev,
                            "definitions": log.definitions,
                            "assumptions": log.assumptions,
                        })
                    })
                    .collect();
                (
                    json!({
                        "schema_version": mathrix_proto::SCHEMA_VERSION,
                        "ok": true,
                        "sessions": list,
                    }),
                    false,
                )
            }
            other => (
                json!({
                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                    "ok": false,
                    "error": { "kind": "syntax", "message": format!("unsupported session action `{other}`") }
                }),
                true,
            ),
        }
    }

    fn tool_numeric(&mut self, args: &Value) -> (Value, bool) {
        let opts = match parse_eval_opts(args) {
            Ok(o) => o,
            Err(msg) => {
                return envelope_error_value(
                    "numeric",
                    DomainDto::Real,
                    AngleDto::Rad,
                    ErrorKind::Syntax,
                    &msg,
                );
            }
        };
        let expr_str = if let Some(raw) = args.get("expr").and_then(Value::as_str) {
            raw.to_owned()
        } else if let Some(op) = args.get("op").and_then(Value::as_str) {
            let op_clean = op.trim();
            if op_clean.is_empty()
                || !op_clean
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return envelope_error_value(
                    "numeric",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Syntax,
                    "`op` must be a valid MathRix function identifier",
                );
            }
            let rendered_args: Vec<String> = args
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|v| match v {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            format!("{op_clean}({})", rendered_args.join(", "))
        } else {
            return envelope_error_value(
                "numeric",
                opts.domain,
                opts.angle,
                ErrorKind::Syntax,
                "mathrix_numeric requires either `expr` or `op` (+ optional `args` array)",
            );
        };
        let session_id = args.get("session_id").and_then(Value::as_str);
        let sup = match self.ensure_worker_with_session(session_id) {
            Ok(s) => s,
            Err(err) => {
                let env = ExternalEnvelope::from_error("numeric", opts.domain, opts.angle, err);
                return (serde_json::to_value(env).unwrap_or(Value::Null), true);
            }
        };
        let resp = sup.run(
            RequestBody::Eval {
                input: expr_str,
                opts: opts.clone(),
            },
            None,
        );
        envelope_from_worker("numeric", &opts, resp.result)
    }

    fn tool_live_canvas(&self, args: &Value) -> (Value, bool) {
        let Some(action_str) = args.get("action").and_then(Value::as_str) else {
            return (
                json!({
                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                    "ok": false,
                    "applied": false,
                    "error": "missing `action`"
                }),
                true,
            );
        };

        // Security invariant: NEVER allow untrusted MCP tool arguments to override the Live IPC
        // endpoint path (prevents arbitrary file overwrite, SMB/NTLM SSRF, and token exfiltration).
        if args.get("endpoint").is_some() {
            return (
                json!({
                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                    "ok": false,
                    "applied": false,
                    "permission_denied_reason": "overriding Live IPC `endpoint` via MCP tool arguments is forbidden; configure --live-pipe or MATHRIX_LIVE_PIPE when starting `mathrix mcp`."
                }),
                true,
            );
        }

        let Some(endpoint) = self.config.live.endpoint.clone() else {
            return (
                json!({
                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                    "ok": false,
                    "applied": false,
                    "permission_denied_reason": "Live AI IPC endpoint is not configured; opt in from MathRix (Ctrl+K -> Enable Live AI Connection) and supply --live-pipe and --live-token."
                }),
                true,
            );
        };

        let token = args
            .get("token")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| self.config.live.token.clone())
            .unwrap_or_default();
        let client_name = args
            .get("client_name")
            .and_then(Value::as_str)
            .map_or_else(|| self.config.live.client_name.clone(), str::to_owned);

        let payload = match action_str {
            "read_worksheet" => LiveAction::ReadWorksheet,
            "append_cell" => {
                let Some(input_code) = args.get("input_code").and_then(Value::as_str) else {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "applied": false,
                            "error": "append_cell requires `input_code`"
                        }),
                        true,
                    );
                };
                if input_code.trim().is_empty() {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "applied": false,
                            "error": "append_cell `input_code` must be non-empty"
                        }),
                        true,
                    );
                }
                LiveAction::AppendCell {
                    input_code: input_code.to_owned(),
                }
            }
            "render_plot_scene" => {
                let Some(expr) = args.get("expr").and_then(Value::as_str) else {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "applied": false,
                            "error": "render_plot_scene requires `expr`"
                        }),
                        true,
                    );
                };
                if expr.trim().is_empty() {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "applied": false,
                            "error": "render_plot_scene `expr` must be non-empty"
                        }),
                        true,
                    );
                }
                let kind = match args.get("scene_kind") {
                    None | Some(Value::Null) => SceneKind::Curve2D,
                    Some(v) => match v.as_str() {
                        Some("curve_2d" | "Curve2D") => SceneKind::Curve2D,
                        Some("polar_2d" | "Polar2D") => SceneKind::Polar2D,
                        Some("surface_3d" | "Surface3D") => SceneKind::Surface3D,
                        Some("frenet_3d" | "Frenet3D") => SceneKind::Frenet3D,
                        Some("vector_field" | "VectorField") => SceneKind::VectorField,
                        Some("phase_portrait" | "PhasePortrait") => SceneKind::PhasePortrait,
                        Some("domain_coloring" | "DomainColoring") => SceneKind::DomainColoring,
                        Some("lp_polytope" | "LpPolytope") => SceneKind::LpPolytope,
                        Some("modular_ec" | "ModularEC") => SceneKind::ModularEC,
                        Some(other) => {
                            return (
                                json!({
                                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                                    "ok": false,
                                    "applied": false,
                                    "error": format!("unsupported `scene_kind` `{other}`")
                                }),
                                true,
                            );
                        }
                        None => {
                            return (
                                json!({
                                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                                    "ok": false,
                                    "applied": false,
                                    "error": "`scene_kind` must be a string"
                                }),
                                true,
                            );
                        }
                    },
                };
                let mut cfg = PlotConfigDto {
                    kind,
                    expr: expr.to_owned(),
                    ..PlotConfigDto::default()
                };
                if let Err(msg) = parse_optional_plot_bounds(args, &mut cfg) {
                    return (
                        json!({
                            "schema_version": mathrix_proto::SCHEMA_VERSION,
                            "ok": false,
                            "applied": false,
                            "error": msg
                        }),
                        true,
                    );
                }
                LiveAction::RenderPlotScene { config: cfg }
            }
            other => {
                return (
                    json!({
                        "schema_version": mathrix_proto::SCHEMA_VERSION,
                        "ok": false,
                        "applied": false,
                        "error": format!("unsupported live_canvas action `{other}`")
                    }),
                    true,
                );
            }
        };

        let req = LiveRequest {
            protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
            token,
            client_name,
            payload,
        };
        match send_live_request(&endpoint, &req) {
            Ok(resp) => {
                let is_err = !resp.applied;
                (serde_json::to_value(resp).unwrap_or(Value::Null), is_err)
            }
            Err(e) => (
                json!({
                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                    "ok": false,
                    "applied": false,
                    "error": e.to_string()
                }),
                true,
            ),
        }
    }
}

/// Runs the blocking JSON-RPC 2.0 MCP server on process stdin/stdout.
pub fn serve_stdio(config: McpConfig) -> io::Result<()> {
    let mut server = McpServer::new(config);
    let stdin = BufReader::new(io::stdin());
    let stdout = BufWriter::new(io::stdout());
    server.serve_io(stdin, stdout)
}

fn parse_optional_finite_bound(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let Some(n) = v.as_f64() else {
                return Err(format!("`{key}` must be a finite number"));
            };
            if !n.is_finite() {
                return Err(format!("`{key}` must be finite"));
            }
            Ok(Some(n))
        }
    }
}

fn parse_optional_plot_bounds(args: &Value, cfg: &mut PlotConfigDto) -> Result<(), String> {
    if let Some(v) = parse_optional_finite_bound(args, "x_min")? {
        cfg.x_min = v;
    }
    if let Some(v) = parse_optional_finite_bound(args, "x_max")? {
        cfg.x_max = v;
    }
    if let Some(v) = parse_optional_finite_bound(args, "y_min")? {
        cfg.y_min = v;
    }
    if let Some(v) = parse_optional_finite_bound(args, "y_max")? {
        cfg.y_max = v;
    }
    if let Some(v) = parse_optional_finite_bound(args, "theta_min")? {
        cfg.theta_min = v;
    }
    if let Some(v) = parse_optional_finite_bound(args, "theta_max")? {
        cfg.theta_max = v;
    }
    if cfg.x_max <= cfg.x_min || !(cfg.x_max - cfg.x_min).is_finite() {
        return Err("plot bounds require finite `x_min < x_max` with finite span".to_owned());
    }
    if cfg.y_max <= cfg.y_min || !(cfg.y_max - cfg.y_min).is_finite() {
        return Err("plot bounds require finite `y_min < y_max` with finite span".to_owned());
    }
    if cfg.theta_max <= cfg.theta_min || !(cfg.theta_max - cfg.theta_min).is_finite() {
        return Err(
            "plot bounds require finite `theta_min < theta_max` with finite span".to_owned(),
        );
    }
    Ok(())
}

fn parse_eval_opts(args: &Value) -> Result<EvalOpts, String> {
    // External API invariant (ADR-0008): ALWAYS default to `rad`, `real`, `en`, `20` digits.
    let digits = match args.get("digits") {
        None | Some(Value::Null) => 20,
        Some(v) => {
            let Some(d) = v.as_u64() else {
                return Err("`digits` must be a positive integer".to_owned());
            };
            d.clamp(1, 10_000) as u32
        }
    };
    let steps_val = args
        .get("steps_level")
        .or_else(|| args.get("steps").filter(|v| !v.is_array()));
    let steps = match steps_val {
        None | Some(Value::Null) => StepLevelDto::None,
        Some(v) => match v.as_str() {
            Some("none") => StepLevelDto::None,
            Some("student") => StepLevelDto::Student,
            Some("standard") => StepLevelDto::Standard,
            Some("engineer") => StepLevelDto::Engineer,
            _ => {
                return Err(
                    "invalid `steps` value (expected `none`, `student`, `standard`, or `engineer`)"
                        .to_owned(),
                );
            }
        },
    };
    let angle = match args.get("angle_unit") {
        None | Some(Value::Null) => AngleDto::Rad,
        Some(v) => match v.as_str() {
            Some("rad") => AngleDto::Rad,
            Some("deg") => AngleDto::Deg,
            _ => return Err("invalid `angle_unit` value (expected `rad` or `deg`)".to_owned()),
        },
    };
    let domain = match args.get("domain") {
        None | Some(Value::Null) => DomainDto::Real,
        Some(v) => match v.as_str() {
            Some("real") => DomainDto::Real,
            Some("complex") => DomainDto::Complex,
            _ => return Err("invalid `domain` value (expected `real` or `complex`)".to_owned()),
        },
    };
    let lang = match args.get("lang") {
        None | Some(Value::Null) => LangDto::En,
        Some(v) => match v.as_str() {
            Some("en") => LangDto::En,
            Some("tr") => LangDto::Tr,
            _ => return Err("invalid `lang` value (expected `en` or `tr`)".to_owned()),
        },
    };
    let goal = match args.get("goal") {
        None | Some(Value::Null) => GoalDto::Auto,
        Some(v) => match v.as_str() {
            Some("auto") => GoalDto::Auto,
            Some("expand") => GoalDto::Expand,
            Some("radicals") => GoalDto::Radicals,
            _ => {
                return Err(
                    "invalid `goal` value (expected `auto`, `expand`, or `radicals`)".to_owned(),
                );
            }
        },
    };
    Ok(EvalOpts {
        digits,
        steps,
        angle,
        domain,
        lang,
        goal,
    })
}

fn envelope_from_worker(
    command: &str,
    opts: &EvalOpts,
    result: Result<mathrix_proto::ResultDto, ErrorDto>,
) -> (Value, bool) {
    match result {
        Ok(dto) => {
            let env = ExternalEnvelope::from_result(command, opts.domain, opts.angle, dto);
            (serde_json::to_value(env).unwrap_or(Value::Null), false)
        }
        Err(err) => {
            let env = ExternalEnvelope::from_error(command, opts.domain, opts.angle, err);
            (serde_json::to_value(env).unwrap_or(Value::Null), true)
        }
    }
}

fn envelope_error_value(
    command: &str,
    domain: DomainDto,
    angle: AngleDto,
    kind: ErrorKind,
    message: &str,
) -> (Value, bool) {
    let env = ExternalEnvelope::from_error(
        command,
        domain,
        angle,
        ErrorDto {
            kind,
            message: message.to_owned(),
            span: None,
        },
    );
    (serde_json::to_value(env).unwrap_or(Value::Null), true)
}

fn jsonrpc_ok(id: &Value, result: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "mathrix_evaluate",
            "description": "Evaluate or simplify a mathematical expression to exact symbolic form, guaranteed decimal digits, optional pedagogical steps, and size estimates for unmaterialized huge powers. Defaults: angle_unit='rad', domain='real', dot decimal.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "expr": { "type": "string", "description": "Canonical dot-decimal mathematical expression." },
                    "digits": { "type": "integer", "minimum": 1, "maximum": 10000, "default": 20 },
                    "steps": { "type": "string", "enum": ["none", "student", "standard", "engineer"], "default": "none" },
                    "goal": { "type": "string", "enum": ["auto", "expand", "radicals"], "default": "auto" },
                    "domain": { "type": "string", "enum": ["real", "complex"], "default": "real" },
                    "angle_unit": { "type": "string", "enum": ["rad", "deg"], "default": "rad" },
                    "lang": { "type": "string", "enum": ["en", "tr"], "default": "en" },
                    "session_id": { "type": "string" }
                },
                "required": ["expr"]
            }
        },
        {
            "name": "mathrix_solve",
            "description": "Solve an algebraic, rational, radical, or absolute-value equation symbolically with ascending exact roots, guaranteed decimals, extraneous root filtering, and optional localized steps.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "equation": { "type": "string", "description": "Equation (e.g. 'x^2 - 4*x + 2 = 0') or bare expression treated as '= 0'." },
                    "equations": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 1 },
                    "var": { "type": "string", "default": "x" },
                    "vars": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 1, "description": "Single-element variable array alias for `var`." },
                    "digits": { "type": "integer", "minimum": 1, "maximum": 10000, "default": 20 },
                    "steps": { "type": "string", "enum": ["none", "student", "standard", "engineer"], "default": "none" },
                    "domain": { "type": "string", "enum": ["real", "complex"], "default": "real" },
                    "angle_unit": { "type": "string", "enum": ["rad", "deg"], "default": "rad" },
                    "lang": { "type": "string", "enum": ["en", "tr"], "default": "en" },
                    "session_id": { "type": "string" }
                }
            }
        },
        {
            "name": "mathrix_verify",
            "description": "Three-valued zero-hallucination mathematical verification: algebraic equivalence (`kind='equiv'`), interactive Layer 2 proof notebook checking (`kind='proof'` with `steps`), or external Lean 4 LSP verification (`kind='lean'`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["equiv", "proof", "lean"], "default": "equiv" },
                    "lhs": { "type": "string" },
                    "rhs": { "type": "string" },
                    "claim": { "type": "string", "description": "Single-string claim ('lhs == rhs', inequality, or Lean claim)." },
                    "steps": {
                        "description": "Line-by-line proof steps array when kind='proof', or step verbosity enum when kind='equiv'.",
                        "oneOf": [
                            { "type": "array", "items": { "type": "string" } },
                            { "type": "string", "enum": ["none", "student", "standard", "engineer"] }
                        ]
                    },
                    "source": { "type": "string", "description": "Raw Lean 4 source when kind='lean'." },
                    "name": { "type": "string", "description": "Optional theorem name when kind='lean'." },
                    "digits": { "type": "integer", "minimum": 1, "maximum": 10000, "default": 20 },
                    "steps_level": { "type": "string", "enum": ["none", "student", "standard", "engineer"], "default": "none" },
                    "domain": { "type": "string", "enum": ["real", "complex"], "default": "real" },
                    "angle_unit": { "type": "string", "enum": ["rad", "deg"], "default": "rad" },
                    "lang": { "type": "string", "enum": ["en", "tr"], "default": "en" },
                    "session_id": { "type": "string" }
                }
            }
        },
        {
            "name": "mathrix_session",
            "description": "Manage bounded multi-turn symbolic sessions (define, undefine, assume, reset, list, create, close). Calls without session_id remain strictly stateless.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["create", "define", "undefine", "assume", "list", "reset", "close"] },
                    "session_id": { "type": "string" },
                    "name": { "type": "string" },
                    "expr": { "type": "string" },
                    "assumption": { "type": "string" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "mathrix_live_canvas",
            "description": "Interact with an open opt-in MathRix GPUI window configured via --live-pipe / MATHRIX_LIVE_PIPE with a 256-bit user session token (read_worksheet, append_cell tagged [AI], or render_plot_scene). Never modifies or deletes user cells.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["read_worksheet", "append_cell", "render_plot_scene"] },
                    "input_code": { "type": "string" },
                    "scene_kind": { "type": "string", "enum": ["curve_2d", "polar_2d", "surface_3d", "frenet_3d", "vector_field", "phase_portrait", "domain_coloring", "lp_polytope", "modular_ec"], "default": "curve_2d" },
                    "expr": { "type": "string" },
                    "x_min": { "type": "number" },
                    "x_max": { "type": "number" },
                    "y_min": { "type": "number" },
                    "y_max": { "type": "number" },
                    "theta_min": { "type": "number" },
                    "theta_max": { "type": "number" },
                    "token": { "type": "string" },
                    "client_name": { "type": "string" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "mathrix_units",
            "description": "Exact SI dimensional analysis and physical unit conversion (length, mass, time, force, energy, power, pressure, velocity, angle, affine temperature °C/°F/K). Rejects incompatible dimensions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "value": { "description": "Exact rational/decimal string or finite number." },
                    "from": { "type": "string", "description": "Source unit expression (e.g. 'km/h', 'kN', 'degC')." },
                    "to": { "type": "string", "description": "Target unit expression (e.g. 'm/s', 'kg*m/s^2', 'K')." }
                },
                "required": ["value", "from", "to"]
            }
        },
        {
            "name": "mathrix_numeric",
            "description": "Execute numerical analysis, ODE RK45, PDE grids, exact rational LP/ILP, finance, Markov chains, queues, statistics, Monte Carlo, and geometric constraint solvers in the isolated compute worker.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "op": { "type": "string", "description": "Built-in operation name (e.g. 'root_newton', 'lp_solve', 'rk45', 'pde_heat_1d', 'triangle_solve', 'markov_stationary', 'black_scholes')." },
                    "args": { "type": "array", "description": "Positional arguments rendered into MathRix syntax." },
                    "expr": { "type": "string", "description": "Alternative direct MathRix call string." },
                    "digits": { "type": "integer", "minimum": 1, "maximum": 10000, "default": 20 },
                    "domain": { "type": "string", "enum": ["real", "complex"], "default": "real" },
                    "angle_unit": { "type": "string", "enum": ["rad", "deg"], "default": "rad" },
                    "session_id": { "type": "string" }
                }
            }
        },
        {
            "name": "mathrix_decide",
            "description": "Layer 1 three-valued mathematical decision engine (proven | refuted with concrete counterexample | unknown) covering propositional logic, 1D RealSet properties, Lebesgue measure claims, algebraic identities, and 1D polynomial inequalities.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "claim": { "type": "string", "description": "Mathematical claim (e.g. 'is_closed(harmonic)', 'measure(fat_cantor(1/3)) = 2/3', 'x^2 + 1 > 0', '(p -> q) <-> (!p | q)')." },
                    "domain": { "type": "string", "enum": ["real", "complex"], "default": "real" },
                    "angle_unit": { "type": "string", "enum": ["rad", "deg"], "default": "rad" }
                },
                "required": ["claim"]
            }
        },
        {
            "name": "mathrix_measure",
            "description": "Compute exact 1D Lebesgue measure m(A) and complete topological/Borel/Baire classification (open, closed, clopen, bounded, compact, connected, dense, nowhere_dense, borel, f_sigma, g_delta) for intervals, unions/complements, {1/n}, Q, R\\Q, Z, Cantor, and fat_cantor(alpha).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "set": { "type": "string", "description": "1D RealSet expression (e.g. 'fat_cantor(1/3)', 'harmonic', 'Q', '[0, 1] U [2, 5]')." }
                },
                "required": ["set"]
            }
        }
    ])
}

fn tool_verify_proof(args: &Value, opts: &EvalOpts, timeout: Duration) -> (Value, bool) {
    let Some(arr) = args.get("steps").and_then(Value::as_array) else {
        return envelope_error_value(
            "verify",
            opts.domain,
            opts.angle,
            ErrorKind::Syntax,
            "verify with kind='proof' requires string array `steps`",
        );
    };
    if arr.len() > MAX_PROOF_STEPS {
        return envelope_error_value(
            "verify",
            opts.domain,
            opts.angle,
            ErrorKind::MemoryLimit,
            "proof step count exceeds safety limit (max 64 steps)",
        );
    }
    let mut steps = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str() else {
            return envelope_error_value(
                "verify",
                opts.domain,
                opts.angle,
                ErrorKind::Syntax,
                "every entry in `steps` must be a string",
            );
        };
        if s.len() > MAX_PROOF_CLAIM_BYTES {
            return envelope_error_value(
                "verify",
                opts.domain,
                opts.angle,
                ErrorKind::MemoryLimit,
                "proof step exceeds maximum length (4096 bytes)",
            );
        }
        steps.push(s.to_owned());
    }
    let ctx = EvalContext {
        angle: match opts.angle {
            AngleDto::Rad => AngleMode::Radian,
            AngleDto::Deg => AngleMode::Degree,
        },
        domain: match opts.domain {
            DomainDto::Real => DomainMode::Real,
            DomainDto::Complex => DomainMode::Complex,
        },
        digits: opts.digits,
    };
    let res =
        match run_bounded_with_cancel(timeout, move |cancel| proof_check(&steps, ctx, &cancel)) {
            Ok(r) => r,
            Err(BoundedExecError::Timeout) => {
                return envelope_error_value(
                    "verify",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Timeout,
                    "proof verification timed out",
                );
            }
            Err(BoundedExecError::Panicked) => {
                return envelope_error_value(
                    "verify",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Internal,
                    "proof verification aborted unexpectedly",
                );
            }
            Err(BoundedExecError::SpawnFailed(msg)) => {
                return envelope_error_value(
                    "verify",
                    opts.domain,
                    opts.angle,
                    ErrorKind::Internal,
                    &format!("failed to schedule bounded proof verification: {msg}"),
                );
            }
        };
    let (verdict_str, counterexample, reason) = match &res.verdict {
        Verdict::Proven { .. } => ("proven", None, None),
        Verdict::Refuted { counterexample, .. } => ("refuted", Some(counterexample.clone()), None),
        Verdict::Unknown { reason } => ("unknown", None, Some(reason.clone())),
    };
    let step_json: Vec<Value> = res
        .step_verdicts
        .iter()
        .map(|st| {
            let status = match &st.verdict {
                Verdict::Proven { .. } => "proven",
                Verdict::Refuted { .. } => "refuted",
                Verdict::Unknown { .. } => "unknown",
            };
            json!({
                "step_number": st.step_number,
                "step": st.step_text,
                "verdict": status,
                "summary": st.verdict.summary(),
            })
        })
        .collect();
    (
        json!({
            "schema_version": mathrix_proto::SCHEMA_VERSION,
            "ok": true,
            "command": "verify",
            "kind": "proof",
            "verdict": verdict_str,
            "steps_checked": res.steps_checked,
            "failed_step": res.failed_step,
            "counterexample": counterexample,
            "reason": reason,
            "step_verdicts": step_json,
        }),
        false,
    )
}

fn tool_verify_lean(args: &Value) -> (Value, bool) {
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("mathrix_claim");
    let source = if let Some(src) = args.get("source").and_then(Value::as_str) {
        if let Err(err) = mathrix_lean::validate_lean4_source_safe(src) {
            return envelope_error_value(
                "verify",
                DomainDto::Real,
                AngleDto::Rad,
                ErrorKind::Domain,
                &err.to_string(),
            );
        }
        src.to_owned()
    } else if let Some(claim) = args.get("claim").and_then(Value::as_str) {
        match emit_lean4_from_claim(name, claim) {
            Ok(s) => s,
            Err(err) => {
                return envelope_error_value(
                    "verify",
                    DomainDto::Real,
                    AngleDto::Rad,
                    ErrorKind::Syntax,
                    &err.to_string(),
                );
            }
        }
    } else if let (Some(l), Some(r)) = (
        args.get("lhs").and_then(Value::as_str),
        args.get("rhs").and_then(Value::as_str),
    ) {
        match emit_lean4_from_claim(name, &format!("{l} = {r}")) {
            Ok(s) => s,
            Err(err) => {
                return envelope_error_value(
                    "verify",
                    DomainDto::Real,
                    AngleDto::Rad,
                    ErrorKind::Syntax,
                    &err.to_string(),
                );
            }
        }
    } else {
        return envelope_error_value(
            "verify",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::Syntax,
            "verify with kind='lean' requires `source`, `claim`, or `lhs`+`rhs`",
        );
    };

    let rep = verify_lean4_source(&source);
    let (verdict_str, reason) = match &rep.verdict {
        LeanVerdict::Verified => ("verified", None),
        LeanVerdict::Refuted { .. } => ("refuted", None),
        LeanVerdict::BackendUnavailable { reason } => ("backend_unavailable", Some(reason.clone())),
    };
    (
        json!({
            "schema_version": mathrix_proto::SCHEMA_VERSION,
            "ok": true,
            "command": "verify",
            "kind": "lean",
            "verdict": verdict_str,
            "reason": reason,
            "lean_source": rep.lean_source,
            "diagnostics": rep.diagnostics,
        }),
        false,
    )
}

fn tool_units(args: &Value) -> (Value, bool) {
    let Some(from_u) = args.get("from").and_then(Value::as_str) else {
        return envelope_error_value(
            "units",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::Syntax,
            "mathrix_units requires string `from`",
        );
    };
    let Some(to_u) = args.get("to").and_then(Value::as_str) else {
        return envelope_error_value(
            "units",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::Syntax,
            "mathrix_units requires string `to`",
        );
    };
    let val_str = match args.get("value") {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => {
            return envelope_error_value(
                "units",
                DomainDto::Real,
                AngleDto::Rad,
                ErrorKind::Syntax,
                "mathrix_units requires numeric or rational string `value`",
            );
        }
    };
    if val_str.len() > MAX_UNITS_VALUE_BYTES {
        return envelope_error_value(
            "units",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::MemoryLimit,
            "units `value` exceeds maximum length (2048 bytes)",
        );
    }
    let rat = if let Some((n, d)) = val_str.split_once('/') {
        match (
            Integer::parse_decimal(n.trim()),
            Integer::parse_decimal(d.trim()),
        ) {
            (Ok(nv), Ok(dv)) => match Rational::new(nv, dv) {
                Ok(q) => q,
                Err(e) => {
                    return envelope_error_value(
                        "units",
                        DomainDto::Real,
                        AngleDto::Rad,
                        ErrorKind::Domain,
                        &format!("invalid rational value `{val_str}`: {e}"),
                    );
                }
            },
            _ => {
                return envelope_error_value(
                    "units",
                    DomainDto::Real,
                    AngleDto::Rad,
                    ErrorKind::Syntax,
                    &format!("invalid rational value `{val_str}`"),
                );
            }
        }
    } else {
        match Rational::from_decimal_str(&val_str) {
            Ok(q) => q,
            Err(_) => {
                return envelope_error_value(
                    "units",
                    DomainDto::Real,
                    AngleDto::Rad,
                    ErrorKind::Syntax,
                    &format!("invalid numeric value `{val_str}`"),
                );
            }
        }
    };

    match convert_rational(&rat, from_u, to_u) {
        Ok(conv) => {
            let exact = if conv.pi_pow == 0 {
                conv.coeff.to_string()
            } else if conv.pi_pow == 1 {
                format!("({})*pi", conv.coeff)
            } else {
                format!("({})*pi^({})", conv.coeff, conv.pi_pow)
            };
            let approx =
                conv.coeff.to_f64_lossy() * std::f64::consts::PI.powi(i32::from(conv.pi_pow));
            (
                json!({
                    "schema_version": mathrix_proto::SCHEMA_VERSION,
                    "ok": true,
                    "command": "units",
                    "from": from_u,
                    "to": to_u,
                    "exact": exact,
                    "pi_power": conv.pi_pow,
                    "decimal": approx,
                }),
                false,
            )
        }
        Err(err) => envelope_error_value(
            "units",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::Domain,
            &err.to_string(),
        ),
    }
}

fn tool_decide(args: &Value, timeout: Duration) -> (Value, bool) {
    let Some(claim) = args.get("claim").and_then(Value::as_str) else {
        return envelope_error_value(
            "decide",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::Syntax,
            "mathrix_decide requires string `claim`",
        );
    };
    if claim.len() > MAX_PROOF_CLAIM_BYTES {
        return envelope_error_value(
            "decide",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::MemoryLimit,
            "decide `claim` exceeds maximum length (4096 bytes)",
        );
    }
    let opts = match parse_eval_opts(args) {
        Ok(o) => o,
        Err(msg) => {
            return envelope_error_value(
                "decide",
                DomainDto::Real,
                AngleDto::Rad,
                ErrorKind::Syntax,
                &msg,
            );
        }
    };
    let ctx = EvalContext {
        angle: match opts.angle {
            AngleDto::Rad => AngleMode::Radian,
            AngleDto::Deg => AngleMode::Degree,
        },
        domain: match opts.domain {
            DomainDto::Real => DomainMode::Real,
            DomainDto::Complex => DomainMode::Complex,
        },
        digits: opts.digits,
    };
    let claim_owned = claim.to_owned();
    let v = match run_bounded_with_cancel(timeout, move |cancel| decide(&claim_owned, ctx, &cancel))
    {
        Ok(verdict) => verdict,
        Err(BoundedExecError::Timeout) => {
            return envelope_error_value(
                "decide",
                opts.domain,
                opts.angle,
                ErrorKind::Timeout,
                "decision procedure timed out",
            );
        }
        Err(BoundedExecError::Panicked) => {
            return envelope_error_value(
                "decide",
                opts.domain,
                opts.angle,
                ErrorKind::Internal,
                "decision procedure aborted unexpectedly",
            );
        }
        Err(BoundedExecError::SpawnFailed(msg)) => {
            return envelope_error_value(
                "decide",
                opts.domain,
                opts.angle,
                ErrorKind::Internal,
                &format!("failed to schedule bounded decision procedure: {msg}"),
            );
        }
    };
    let payload = match v {
        Verdict::Proven {
            method,
            certificate,
        } => json!({
            "schema_version": mathrix_proto::SCHEMA_VERSION,
            "ok": true,
            "command": "decide",
            "verdict": "proven",
            "method": method,
            "certificate": certificate,
            "counterexample": Value::Null,
        }),
        Verdict::Refuted {
            method,
            counterexample,
        } => json!({
            "schema_version": mathrix_proto::SCHEMA_VERSION,
            "ok": true,
            "command": "decide",
            "verdict": "refuted",
            "method": method,
            "counterexample": counterexample,
        }),
        Verdict::Unknown { reason } => json!({
            "schema_version": mathrix_proto::SCHEMA_VERSION,
            "ok": true,
            "command": "decide",
            "verdict": "unknown",
            "reason": reason,
            "counterexample": Value::Null,
        }),
    };
    (payload, false)
}

fn tool_measure(args: &Value, timeout: Duration) -> (Value, bool) {
    let Some(set_str) = args.get("set").and_then(Value::as_str) else {
        return envelope_error_value(
            "measure",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::Syntax,
            "mathrix_measure requires string `set`",
        );
    };
    if set_str.len() > MAX_MEASURE_SET_BYTES {
        return envelope_error_value(
            "measure",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorKind::MemoryLimit,
            "measure `set` exceeds maximum length (4096 bytes)",
        );
    }
    let set_owned = set_str.to_owned();
    let cls = match run_bounded_with_cancel(timeout, move |_cancel| {
        parse_real_set(&set_owned).map(|s| set_classify(&s))
    }) {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            return envelope_error_value(
                "measure",
                DomainDto::Real,
                AngleDto::Rad,
                ErrorKind::Domain,
                &e.to_string(),
            );
        }
        Err(BoundedExecError::Timeout) => {
            return envelope_error_value(
                "measure",
                DomainDto::Real,
                AngleDto::Rad,
                ErrorKind::Timeout,
                "set measure classification timed out",
            );
        }
        Err(BoundedExecError::Panicked) => {
            return envelope_error_value(
                "measure",
                DomainDto::Real,
                AngleDto::Rad,
                ErrorKind::Internal,
                "set measure classification aborted unexpectedly",
            );
        }
        Err(BoundedExecError::SpawnFailed(msg)) => {
            return envelope_error_value(
                "measure",
                DomainDto::Real,
                AngleDto::Rad,
                ErrorKind::Internal,
                &format!("failed to schedule bounded measure task: {msg}"),
            );
        }
    };
    let (measure_exact, measure_decimal) = match &cls.measure {
        MeasureValue::Finite(q) => (q.to_string(), json!(q.to_f64_lossy())),
        MeasureValue::Infinite => ("inf".to_owned(), Value::Null),
    };
    (
        json!({
            "schema_version": mathrix_proto::SCHEMA_VERSION,
            "ok": true,
            "command": "measure",
            "set": set_str,
            "lebesgue_measure": measure_exact,
            "lebesgue_decimal": measure_decimal,
            "properties": {
                "open": cls.open,
                "closed": cls.closed,
                "clopen": cls.clopen,
                "bounded": cls.bounded,
                "compact": cls.compact,
                "connected": cls.connected,
                "dense": cls.dense,
                "nowhere_dense": cls.nowhere_dense,
                "borel": cls.borel,
                "f_sigma": cls.f_sigma,
                "g_delta": cls.g_delta,
            },
            "summary": cls.summary,
        }),
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_ping_tools_list_and_session_protocol() {
        let mut srv = McpServer::new(McpConfig::default());

        let init = srv
            .handle_raw_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .expect("initialize response");
        assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
        assert_eq!(init["result"]["serverInfo"]["name"], "mathrix-mcp");

        // Notification must emit zero output.
        assert!(
            srv.handle_raw_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );

        let ping = srv
            .handle_raw_line(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#)
            .expect("ping response");
        assert_eq!(ping["result"], json!({}));

        let list = srv
            .handle_raw_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#)
            .expect("tools/list response");
        let tools = list["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 9);

        // Verify new roadmap MCP tools: units, decide, measure, verify(proof), verify(lean).
        let u = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"mathrix_units","arguments":{"value":100,"from":"km/h","to":"m/s"}}}"#,
            )
            .expect("units response");
        assert_eq!(u["result"]["isError"], false);
        let u_body: Value =
            serde_json::from_str(u["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(u_body["exact"], "250/9");

        let d = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"mathrix_decide","arguments":{"claim":"is_closed(harmonic)"}}}"#,
            )
            .expect("decide response");
        let d_body: Value =
            serde_json::from_str(d["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(d_body["verdict"], "refuted");

        let m = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"mathrix_measure","arguments":{"set":"fat_cantor(1/3)"}}}"#,
            )
            .expect("measure response");
        let m_body: Value =
            serde_json::from_str(m["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(m_body["lebesgue_measure"], "2/3");
        assert_eq!(m_body["properties"]["compact"], true);

        let p = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"mathrix_verify","arguments":{"kind":"proof","steps":["(x + 1)^2","x^2 + 1"]}}}"#,
            )
            .expect("verify proof response");
        let p_body: Value =
            serde_json::from_str(p["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(p_body["verdict"], "refuted");
        assert_eq!(p_body["failed_step"], 2);

        let l = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"mathrix_verify","arguments":{"kind":"lean","claim":"2 + 2 = 4"}}}"#,
            )
            .expect("verify lean response");
        let l_body: Value =
            serde_json::from_str(l["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            l_body["lean_source"]
                .as_str()
                .unwrap()
                .contains("theorem mathrix_claim")
        );

        let sess = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"mathrix_session","arguments":{"action":"define","session_id":"s1","name":"k","expr":"21"}}}"#,
            )
            .expect("session define response");
        assert_eq!(sess["result"]["isError"], false);
        let text = sess["result"]["content"][0]["text"].as_str().unwrap();
        let body: Value = serde_json::from_str(text).unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["definitions"][0][0], "k");
    }

    #[test]
    fn mcp_rejects_invalid_jsonrpc_endpoint_override_and_huge_lines() {
        let mut srv = McpServer::new(McpConfig::default());

        // Non-object and missing jsonrpc/method must return -32600 even without id!
        for bad in ["{}", "[]", "42", r#"{"id":1,"method":"ping"}"#] {
            let resp = srv.handle_raw_line(bad).expect("invalid request error");
            assert_eq!(resp["error"]["code"], -32600, "for input {bad}");
        }

        // Non-object params.arguments must return -32602.
        let bad_args = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"mathrix_evaluate","arguments":"not-an-object"}}"#,
            )
            .expect("invalid params");
        assert_eq!(bad_args["error"]["code"], -32602);

        // Endpoint override in tool_live_canvas MUST be rejected (blocks file overwrite & SSRF).
        let ssrf = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"mathrix_live_canvas","arguments":{"action":"read_worksheet","endpoint":"C:\\Users\\victim\\file.docx"}}}"#,
            )
            .expect("endpoint rejection");
        assert_eq!(ssrf["result"]["isError"], true);

        // Digits clamping must clamp as u64 BEFORE casting to u32!
        let opts = parse_eval_opts(&json!({ "digits": 4_294_967_296_u64 })).unwrap();
        assert_eq!(opts.digits, 10_000);
        assert!(parse_eval_opts(&json!({ "angle_unit": "gradians" })).is_err());

        // Bounded reader rejects oversized line and continues serving the next valid line.
        let mut payload = vec![b'a'; MAX_MCP_LINE_BYTES + 128];
        payload.push(b'\n');
        payload.extend_from_slice(br#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#);
        payload.push(b'\n');
        let mut out = Vec::new();
        srv.serve_io(io::Cursor::new(payload), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let r0: Value = serde_json::from_str(lines[0]).unwrap();
        let r1: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(r0["error"]["code"], -32600);
        assert_eq!(r1["id"], 9);
    }

    #[test]
    fn audit_mcp_bigint_units_schema_alignment_versioning_lean_guard_and_bounds() {
        let mut srv = McpServer::new(McpConfig::default());

        // 1. Arbitrary-precision rational > i64::MAX in mathrix_units must NOT overflow.
        let big_u = srv
            .handle_raw_line(
                r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"mathrix_units","arguments":{"value":"100000000000000000000/3","from":"km","to":"m"}}}"#,
            )
            .expect("big units response");
        assert_eq!(big_u["result"]["isError"], false);
        let big_body: Value =
            serde_json::from_str(big_u["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(big_body["exact"], "100000000000000000000000/3");

        // 2. tool_session & tool_live_canvas error envelopes must always include schema_version.
        for call in [
            r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"mathrix_session","arguments":{"action":"define"}}}"#,
            r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"mathrix_session","arguments":{"action":"define","name":"x"}}}"#,
            r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"mathrix_session","arguments":{"action":"undefine"}}}"#,
            r#"{"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"mathrix_session","arguments":{"action":"assume"}}}"#,
            r#"{"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"mathrix_live_canvas","arguments":{"action":"read_worksheet"}}}"#,
            r#"{"jsonrpc":"2.0","id":26,"method":"tools/call","params":{"name":"mathrix_live_canvas","arguments":{}}}"#,
        ] {
            let resp = srv.handle_raw_line(call).expect("error response");
            assert_eq!(resp["result"]["isError"], true);
            let body: Value =
                serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap())
                    .unwrap();
            assert_eq!(
                body["schema_version"],
                mathrix_proto::SCHEMA_VERSION,
                "missing schema_version on {call}: {body}"
            );
        }

        // 3. Schema alignment: mathrix_solve advertises `vars`, mathrix_verify advertises `steps` + `steps_level`.
        let list = srv
            .handle_raw_line(r#"{"jsonrpc":"2.0","id":27,"method":"tools/list"}"#)
            .expect("tools/list");
        let tools = list["result"]["tools"].as_array().unwrap();
        let solve_tool = tools.iter().find(|t| t["name"] == "mathrix_solve").unwrap();
        assert!(solve_tool["inputSchema"]["properties"]["vars"].is_object());
        let verify_tool = tools
            .iter()
            .find(|t| t["name"] == "mathrix_verify")
            .unwrap();
        assert!(verify_tool["inputSchema"]["properties"]["steps"].is_object());
        assert!(verify_tool["inputSchema"]["properties"]["steps_level"].is_object());

        // 4. Lean RCE injection blocked in BOTH `claim` and `source`.
        let lean_claim_inj = srv
            .handle_raw_line(
                &serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": 28,
                    "method": "tools/call",
                    "params": {
                        "name": "mathrix_verify",
                        "arguments": {
                            "kind": "lean",
                            "claim": "2 = 2\n#eval IO.println \"pwn\""
                        }
                    }
                }))
                .unwrap(),
            )
            .expect("lean claim injection rejection");
        assert_eq!(lean_claim_inj["result"]["isError"], true);

        let lean_src_inj = srv
            .handle_raw_line(
                &serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": 29,
                    "method": "tools/call",
                    "params": {
                        "name": "mathrix_verify",
                        "arguments": {
                            "kind": "lean",
                            "source": "#eval IO.Process.run { cmd := \"whoami\" }"
                        }
                    }
                }))
                .unwrap(),
            )
            .expect("lean source injection rejection");
        assert_eq!(lean_src_inj["result"]["isError"], true);

        // 5. Oversized decide/measure/proof payloads return resource_limit cleanly.
        let huge_claim = "x + ".repeat(1500);
        let decide_big = srv
            .handle_raw_line(
                &serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": 30,
                    "method": "tools/call",
                    "params": {
                        "name": "mathrix_decide",
                        "arguments": { "claim": huge_claim }
                    }
                }))
                .unwrap(),
            )
            .expect("decide oversize rejection");
        assert_eq!(decide_big["result"]["isError"], true);

        let measure_big = srv
            .handle_raw_line(
                &serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": 31,
                    "method": "tools/call",
                    "params": {
                        "name": "mathrix_measure",
                        "arguments": { "set": "[0, 1] U ".repeat(600) }
                    }
                }))
                .unwrap(),
            )
            .expect("measure oversize rejection");
        assert_eq!(measure_big["result"]["isError"], true);

        let many_steps: Vec<&str> = vec!["1 = 1"; 70];
        let proof_big = srv
            .handle_raw_line(
                &serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": 32,
                    "method": "tools/call",
                    "params": {
                        "name": "mathrix_verify",
                        "arguments": { "kind": "proof", "steps": many_steps }
                    }
                }))
                .unwrap(),
            )
            .expect("proof oversize rejection");
        assert_eq!(proof_big["result"]["isError"], true);
    }
}
