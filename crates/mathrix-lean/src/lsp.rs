//! External Lean 4 Language Server Protocol (`lean --server`) JSON-RPC 2.0 client over stdio
//! with exact `Content-Length` framing.

use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::LeanError;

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
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl std::fmt::Debug for LeanLspClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LeanLspClient")
            .field("pid", &self.child.id())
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
            child,
            stdin: BufWriter::new(stdin),
            stdout: BufReader::new(stdout),
            next_id: 1,
        })
    }

    /// Performs LSP `initialize` + `initialized` handshake, opens `lean_source` in memory,
    /// waits for `textDocument/publishDiagnostics`, and shuts down cleanly.
    pub fn check_document(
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
        for _ in 0..32 {
            let Some(msg) = read_lsp_message(&mut self.stdout).map_err(LeanError::Io)? else {
                break;
            };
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

        // Collect `textDocument/publishDiagnostics` for our document URI.
        let mut diagnostics = Vec::new();
        let mut received_diag = false;
        for _ in 0..64 {
            let Some(msg) = read_lsp_message(&mut self.stdout).map_err(LeanError::Io)? else {
                break;
            };
            if msg.get("method").and_then(Value::as_str) == Some("textDocument/publishDiagnostics")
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
                break;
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

        if !received_diag {
            return Err(LeanError::Protocol(
                "Lean LSP server exited without publishing diagnostics".to_owned(),
            ));
        }

        Ok(diagnostics)
    }
}

impl Drop for LeanLspClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Verifies Lean 4 source code using an explicit LSP server command.
pub fn verify_lean4_with_command(
    program: &str,
    args: &[&str],
    extra_env: &[(&str, &str)],
    lean_source: &str,
) -> Result<LeanCheckReport, LeanError> {
    let mut client = LeanLspClient::spawn(program, args, extra_env)?;
    let diagnostics = client.check_document("file:///mathrix_check.lean", lean_source)?;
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
/// [`LeanVerdict::BackendUnavailable`] when Lean 4 is not installed locally.
pub fn verify_lean4_source(lean_source: &str) -> LeanCheckReport {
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
