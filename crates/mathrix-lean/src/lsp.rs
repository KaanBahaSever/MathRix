//! External Lean 4 Language Server Protocol (`lean --server`) JSON-RPC 2.0 client over stdio
//! with exact `Content-Length` framing, `$/lean/fileProgress` completion tracking, server-request
//! replies, and hard timeout watchdog protection.

use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::LeanError;
use crate::emit::validate_lean4_source_safe;

/// Default hard wall-clock timeout for a single Lean 4 LSP verification request.
pub const DEFAULT_LSP_TIMEOUT: Duration = Duration::from_secs(10);

/// Availability status of a local Lean 4 toolchain binary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LeanStatus {
    Available {
        binary_path: String,
        version: String,
    },
    BackendUnavailable {
        reason: String,
    },
}

/// One diagnostic emitted by the Lean 4 LSP server (`textDocument/publishDiagnostics`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeanDiagnostic {
    /// LSP severity (`1 = Error`, `2 = Warning`, `3 = Information`, `4 = Hint`).
    pub severity: u32,
    pub line: u32,
    pub character: u32,
    pub message: String,
}

/// Three-valued Lean 4 verification outcome (never fakes verification when `lean` is absent).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum LeanVerdict {
    Verified,
    Refuted { diagnostics: Vec<LeanDiagnostic> },
    BackendUnavailable { reason: String },
}

/// Full report returned by [`verify_lean4_source`] / [`verify_lean4_with_command`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeanCheckReport {
    pub verdict: LeanVerdict,
    pub lean_source: String,
    pub diagnostics: Vec<LeanDiagnostic>,
}

/// Probes whether a local `lean` executable is installed (honoring `MATHRIX_LEAN_BIN` override).
pub fn probe_lean_binary() -> LeanStatus {
    let bin = std::env::var("MATHRIX_LEAN_BIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "lean".to_owned());

    match Command::new(&bin).arg("--version").output() {
        Ok(out) if out.status.success() => {
            let ver = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            LeanStatus::Available {
                binary_path: bin,
                version: if ver.is_empty() {
                    "lean4".to_owned()
                } else {
                    ver
                },
            }
        }
        Ok(out) => LeanStatus::BackendUnavailable {
            reason: format!("`{bin} --version` exited with status {}", out.status),
        },
        Err(err) => LeanStatus::BackendUnavailable {
            reason: format!(
                "local Lean 4 binary `{bin}` not found on PATH ({err}); install elan/lean4 or set MATHRIX_LEAN_BIN"
            ),
        },
    }
}

/// Writes one JSON-RPC 2.0 message with mandatory LSP `Content-Length` framing.
pub fn write_lsp_message<W: Write>(writer: &mut W, payload: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(payload).map_err(io::Error::other)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

/// Reads one `Content-Length`-framed JSON-RPC 2.0 message from an LSP stream (`Ok(None)` on EOF).
pub fn read_lsp_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    let mut content_len: Option<usize> = None;
    let mut header_line = String::new();
    loop {
        header_line.clear();
        let n = reader.read_line(&mut header_line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = header_line.trim();
        if trimmed.is_empty() {
            if content_len.is_some() {
                break;
            }
            continue;
        }
        if let Some((key, val)) = trimmed.split_once(':')
            && key.trim().eq_ignore_ascii_case("content-length")
        {
            let parsed = val.trim().parse::<usize>().map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid Content-Length header: {e}"),
                )
            })?;
            // Guard against runaway allocations from malformed servers (16 MiB cap).
            if parsed > 16 * 1024 * 1024 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "LSP payload exceeds 16 MiB safety cap",
                ));
            }
            content_len = Some(parsed);
        }
    }

    let len = content_len.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length header")
    })?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let msg: Value = serde_json::from_slice(&body).map_err(|e| {
        io::Error::new(io::ErrorKind::InvalidData, format!("invalid LSP JSON: {e}"))
    })?;
    Ok(Some(msg))
}

/// Stateful JSON-RPC 2.0 LSP client connected to an external `lean --server` child process.
pub struct LeanLspClient {
    child: Arc<Mutex<Child>>,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl std::fmt::Debug for LeanLspClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pid = self.child.lock().ok().map(|c| c.id());
        f.debug_struct("LeanLspClient")
            .field("pid", &pid)
            .field("next_id", &self.next_id)
            .finish_non_exhaustive()
    }
}

impl LeanLspClient {
    /// Spawns an external Lean 4 LSP server process (`program args...`).
    pub fn spawn(
        program: &str,
        args: &[&str],
        extra_env: &[(&str, &str)],
    ) -> Result<Self, LeanError> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for &(k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| LeanError::Unavailable(format!("failed to spawn `{program}`: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| LeanError::Protocol("child stdin unavailable".to_owned()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| LeanError::Protocol("child stdout unavailable".to_owned()))?;
        Ok(Self {
            child: Arc::new(Mutex::new(child)),
            stdin: BufWriter::new(stdin),
            stdout: BufReader::new(stdout),
            next_id: 1,
        })
    }

    /// Performs LSP `initialize` + `initialized` handshake, opens `lean_source` in memory,
    /// waits for `$/lean/fileProgress` completion + `textDocument/publishDiagnostics` within
    /// [`DEFAULT_LSP_TIMEOUT`], and shuts down cleanly.
    pub fn check_document(
        &mut self,
        uri: &str,
        lean_source: &str,
    ) -> Result<Vec<LeanDiagnostic>, LeanError> {
        self.check_document_with_timeout(uri, lean_source, DEFAULT_LSP_TIMEOUT)
    }

    /// Same as [`Self::check_document`] with an explicit wall-clock deadline enforced by a
    /// watchdog thread that kills the child process on expiration.
    pub fn check_document_with_timeout(
        &mut self,
        uri: &str,
        lean_source: &str,
        timeout: Duration,
    ) -> Result<Vec<LeanDiagnostic>, LeanError> {
        let finished = Arc::new(AtomicBool::new(false));
        let timed_out = Arc::new(AtomicBool::new(false));
        let child_ref = Arc::clone(&self.child);
        let fin_ref = Arc::clone(&finished);
        let to_ref = Arc::clone(&timed_out);
        let deadline = Instant::now() + timeout;

        let watchdog = std::thread::spawn(move || {
            while !fin_ref.load(Ordering::Acquire) {
                let now = Instant::now();
                if now >= deadline {
                    to_ref.store(true, Ordering::Release);
                    if let Ok(mut guard) = child_ref.lock() {
                        let _ = guard.kill();
                    }
                    break;
                }
                let rem = deadline.saturating_duration_since(now);
                std::thread::sleep(rem.min(Duration::from_millis(20)));
            }
        });

        let result = self.check_document_inner(uri, lean_source);

        finished.store(true, Ordering::Release);
        let _ = watchdog.join();

        if timed_out.load(Ordering::Acquire) {
            return Err(LeanError::Timeout(timeout.as_millis() as u64));
        }
        result
    }

    fn maybe_reply_server_request(&mut self, msg: &Value) -> Result<bool, LeanError> {
        if let (Some(id), Some(_method)) =
            (msg.get("id"), msg.get("method").and_then(Value::as_str))
        {
            // Reply to server-initiated JSON-RPC requests (e.g. `window/workDoneProgress/create`,
            // `client/registerCapability`) so the LSP server never deadlocks waiting for a reply.
            write_lsp_message(
                &mut self.stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": Value::Null
                }),
            )
            .map_err(LeanError::Io)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn check_document_inner(
        &mut self,
        uri: &str,
        lean_source: &str,
    ) -> Result<Vec<LeanDiagnostic>, LeanError> {
        let init_id = self.next_id;
        self.next_id += 1;
        write_lsp_message(
            &mut self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": init_id,
                "method": "initialize",
                "params": {
                    "processId": std::process::id(),
                    "rootUri": Value::Null,
                    "capabilities": {}
                }
            }),
        )
        .map_err(LeanError::Io)?;

        // Wait for `initialize` response.
        let mut got_init = false;
        for _ in 0..64 {
            let Some(msg) = read_lsp_message(&mut self.stdout).map_err(LeanError::Io)? else {
                break;
            };
            if self.maybe_reply_server_request(&msg)? {
                continue;
            }
            if msg.get("id").and_then(Value::as_u64) == Some(init_id) {
                got_init = true;
                break;
            }
        }
        if !got_init {
            return Err(LeanError::Protocol(
                "Lean LSP server closed before answering `initialize`".to_owned(),
            ));
        }

        // Send `initialized` notification.
        write_lsp_message(
            &mut self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": "initialized",
                "params": {}
            }),
        )
        .map_err(LeanError::Io)?;

        // Open virtual document containing the generated Lean 4 theorem.
        write_lsp_message(
            &mut self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": uri,
                        "languageId": "lean4",
                        "version": 1,
                        "text": lean_source
                    }
                }
            }),
        )
        .map_err(LeanError::Io)?;

        // Collect `textDocument/publishDiagnostics` AND wait for Lean's `$/lean/fileProgress`
        // `processing: []` completion signal so initial empty diagnostics before elaboration
        // finishes can NEVER trigger a false `Verified` verdict!
        let mut diagnostics = Vec::new();
        let mut received_diag = false;
        let mut saw_file_progress = false;
        let mut processing_done = false;

        for _ in 0..512 {
            let Some(msg) = read_lsp_message(&mut self.stdout).map_err(LeanError::Io)? else {
                break;
            };
            if self.maybe_reply_server_request(&msg)? {
                continue;
            }
            let method = msg.get("method").and_then(Value::as_str);
            if method == Some("$/lean/fileProgress")
                && let Some(params) = msg.get("params")
                && params.pointer("/textDocument/uri").and_then(Value::as_str) == Some(uri)
            {
                saw_file_progress = true;
                let empty_processing = params
                    .get("processing")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty);
                if empty_processing {
                    processing_done = true;
                    break;
                }
                continue;
            }
            if method == Some("textDocument/publishDiagnostics")
                && let Some(params) = msg.get("params")
                && params.get("uri").and_then(Value::as_str) == Some(uri)
            {
                if let Some(arr) = params.get("diagnostics").and_then(Value::as_array) {
                    diagnostics.clear();
                    for item in arr {
                        let severity =
                            item.get("severity").and_then(Value::as_u64).unwrap_or(1) as u32;
                        let line = item
                            .pointer("/range/start/line")
                            .and_then(Value::as_u64)
                            .unwrap_or(0) as u32;
                        let character = item
                            .pointer("/range/start/character")
                            .and_then(Value::as_u64)
                            .unwrap_or(0) as u32;
                        let message = item
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("Lean diagnostic")
                            .to_owned();
                        diagnostics.push(LeanDiagnostic {
                            severity,
                            line,
                            character,
                            message,
                        });
                    }
                }
                received_diag = true;
                // Only stop immediately on a non-empty error diagnostic if we haven't seen fileProgress
                // (never stop on an empty `[]` diagnostic before `$/lean/fileProgress` finishes!).
                if processing_done {
                    break;
                }
            }
        }

        // Polite shutdown + exit.
        let shutdown_id = self.next_id;
        self.next_id += 1;
        let _ = write_lsp_message(
            &mut self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": shutdown_id,
                "method": "shutdown",
                "params": Value::Null
            }),
        );
        let _ = write_lsp_message(
            &mut self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": "exit",
                "params": Value::Null
            }),
        );

        let early_diag_done = received_diag && !saw_file_progress && !diagnostics.is_empty();
        if !processing_done && !early_diag_done {
            return Err(LeanError::Protocol(
                "Lean LSP server exited before completing file elaboration (`$/lean/fileProgress`)"
                    .to_owned(),
            ));
        }

        Ok(diagnostics)
    }
}

impl Drop for LeanLspClient {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.lock() {
            let _ = guard.kill();
            let _ = guard.wait();
        }
    }
}

/// Verifies Lean 4 source code using an explicit LSP server command with [`DEFAULT_LSP_TIMEOUT`].
pub fn verify_lean4_with_command(
    program: &str,
    args: &[&str],
    extra_env: &[(&str, &str)],
    lean_source: &str,
) -> Result<LeanCheckReport, LeanError> {
    verify_lean4_with_command_timeout(program, args, extra_env, lean_source, DEFAULT_LSP_TIMEOUT)
}

/// Verifies Lean 4 source code using an explicit LSP server command and custom wall-clock timeout.
pub fn verify_lean4_with_command_timeout(
    program: &str,
    args: &[&str],
    extra_env: &[(&str, &str)],
    lean_source: &str,
    timeout: Duration,
) -> Result<LeanCheckReport, LeanError> {
    validate_lean4_source_safe(lean_source)?;
    let mut client = LeanLspClient::spawn(program, args, extra_env)?;
    let diagnostics =
        client.check_document_with_timeout("file:///mathrix_check.lean", lean_source, timeout)?;
    let errors: Vec<LeanDiagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity == 1)
        .cloned()
        .collect();
    let verdict = if errors.is_empty() {
        LeanVerdict::Verified
    } else {
        LeanVerdict::Refuted {
            diagnostics: errors,
        }
    };
    Ok(LeanCheckReport {
        verdict,
        lean_source: lean_source.to_owned(),
        diagnostics,
    })
}

/// Verifies Lean 4 source code via local `lean --server`, returning honest
/// [`LeanVerdict::BackendUnavailable`] when Lean 4 is not installed locally (or refusing unsafe
/// Lean commands before spawning).
pub fn verify_lean4_source(lean_source: &str) -> LeanCheckReport {
    if let Err(err) = validate_lean4_source_safe(lean_source) {
        return LeanCheckReport {
            verdict: LeanVerdict::Refuted {
                diagnostics: vec![LeanDiagnostic {
                    severity: 1,
                    line: 0,
                    character: 0,
                    message: err.to_string(),
                }],
            },
            lean_source: lean_source.to_owned(),
            diagnostics: vec![LeanDiagnostic {
                severity: 1,
                line: 0,
                character: 0,
                message: err.to_string(),
            }],
        };
    }
    match probe_lean_binary() {
        LeanStatus::BackendUnavailable { reason } => LeanCheckReport {
            verdict: LeanVerdict::BackendUnavailable { reason },
            lean_source: lean_source.to_owned(),
            diagnostics: Vec::new(),
        },
        LeanStatus::Available { binary_path, .. } => {
            match verify_lean4_with_command(&binary_path, &["--server"], &[], lean_source) {
                Ok(report) => report,
                Err(err) => LeanCheckReport {
                    verdict: LeanVerdict::BackendUnavailable {
                        reason: err.to_string(),
                    },
                    lean_source: lean_source.to_owned(),
                    diagnostics: Vec::new(),
                },
            }
        }
    }
}
