#![forbid(unsafe_code)]

//! End-to-end Lean 4 LSP protocol test using a real child subprocess speaking raw
//! `Content-Length`-framed JSON-RPC 2.0 over OS stdio pipes (zero external dependencies).
//!
//! Verifies:
//! 1. Initial empty `publishDiagnostics` BEFORE `$/lean/fileProgress` finishes NEVER causes a
//!    false `Verified` verdict on a false theorem!
//! 2. Server-initiated JSON-RPC requests (`window/workDoneProgress/create`) are answered without
//!    deadlocking.
//! 3. A hung LSP server is cleanly killed by the hard timeout watchdog (`LeanError::Timeout`).

use std::io::{self, BufReader, BufWriter};
use std::time::Duration;

use mathrix_lean::{
    LeanError, LeanVerdict, emit_lean4_from_claim, read_lsp_message, verify_lean4_with_command,
    verify_lean4_with_command_timeout, write_lsp_message,
};
use serde_json::{Value, json};

fn run_mock_server(hang_mode: bool) {
    let mut reader = BufReader::new(io::stdin());
    let mut writer = BufWriter::new(io::stdout());
    while let Ok(Some(msg)) = read_lsp_message(&mut reader) {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        match method {
            "initialize" => {
                let id = msg.get("id").cloned().unwrap_or(Value::Null);
                let _ = write_lsp_message(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "capabilities": { "textDocumentSync": 1 },
                            "serverInfo": { "name": "mock-lean4-lsp", "version": "4.14.0" }
                        }
                    }),
                );
            }
            "textDocument/didOpen" => {
                if hang_mode {
                    // Simulate a hung Lean server that never sends diagnostics or fileProgress.
                    std::thread::sleep(Duration::from_secs(30));
                    break;
                }
                let uri = msg
                    .pointer("/params/textDocument/uri")
                    .and_then(Value::as_str)
                    .unwrap_or("file:///mathrix_check.lean");
                let text = msg
                    .pointer("/params/textDocument/text")
                    .and_then(Value::as_str)
                    .unwrap_or("");

                // 1. Send a server-initiated JSON-RPC request to verify client replies without deadlock.
                let _ = write_lsp_message(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": 999,
                        "method": "window/workDoneProgress/create",
                        "params": { "token": "lean-elab" }
                    }),
                );

                // 2. Mimic real Lean 4: send an INITIAL EMPTY `publishDiagnostics` + in-progress
                // `$/lean/fileProgress` BEFORE real elaboration diagnostics!
                let _ = write_lsp_message(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "textDocument/publishDiagnostics",
                        "params": { "uri": uri, "diagnostics": [] }
                    }),
                );
                let _ = write_lsp_message(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "$/lean/fileProgress",
                        "params": {
                            "textDocument": { "uri": uri, "version": 1 },
                            "processing": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 2, "character": 0 } }, "kind": 1 }]
                        }
                    }),
                );

                // 3. Emit REAL diagnostics after elaboration, then `$/lean/fileProgress` `[]`!
                let diagnostics = if text.contains("1 = 2") {
                    json!([
                        {
                            "range": {
                                "start": { "line": 1, "character": 2 },
                                "end": { "line": 1, "character": 8 }
                            },
                            "severity": 1,
                            "message": "tactic 'decide' proved that the proposition is false"
                        }
                    ])
                } else {
                    json!([])
                };
                let _ = write_lsp_message(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "textDocument/publishDiagnostics",
                        "params": {
                            "uri": uri,
                            "diagnostics": diagnostics
                        }
                    }),
                );
                let _ = write_lsp_message(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "$/lean/fileProgress",
                        "params": {
                            "textDocument": { "uri": uri, "version": 1 },
                            "processing": []
                        }
                    }),
                );
            }
            "shutdown" => {
                let id = msg.get("id").cloned().unwrap_or(Value::Null);
                let _ = write_lsp_message(
                    &mut writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null }),
                );
            }
            "exit" => break,
            _ => {}
        }
    }
}

fn main() {
    match std::env::var("MATHRIX_MOCK_LEAN_LSP").ok().as_deref() {
        Some("1") => {
            run_mock_server(false);
            return;
        }
        Some("hang") => {
            run_mock_server(true);
            return;
        }
        _ => {}
    }

    let exe = std::env::current_exe().expect("test binary path");
    let exe_str = exe.to_str().expect("valid UTF-8 path");
    let env = [("MATHRIX_MOCK_LEAN_LSP", "1")];

    // 1. Valid theorem -> Verified after `$/lean/fileProgress` `[]`.
    let ok_src = emit_lean4_from_claim("two_plus_two", "2 + 2 = 4").unwrap();
    let ok_rep =
        verify_lean4_with_command(exe_str, &[], &env, &ok_src).expect("mock LSP verified report");
    assert_eq!(ok_rep.verdict, LeanVerdict::Verified);
    assert!(ok_rep.diagnostics.is_empty());

    // 2. False theorem MUST be Refuted even though an initial empty `publishDiagnostics` arrived first!
    let bad_src = emit_lean4_from_claim("false_claim", "1 = 2").unwrap();
    let bad_rep =
        verify_lean4_with_command(exe_str, &[], &env, &bad_src).expect("mock LSP refuted report");
    match bad_rep.verdict {
        LeanVerdict::Refuted { diagnostics } => {
            assert_eq!(diagnostics.len(), 1);
            assert!(diagnostics[0].message.contains("false"));
        }
        other => panic!(
            "expected Refuted verdict (must not accept initial empty diagnostics), got {other:?}"
        ),
    }

    // 3. Hung LSP server MUST terminate cleanly with `LeanError::Timeout`!
    let hang_env = [("MATHRIX_MOCK_LEAN_LSP", "hang")];
    let hang_err = verify_lean4_with_command_timeout(
        exe_str,
        &[],
        &hang_env,
        &ok_src,
        Duration::from_millis(250),
    )
    .expect_err("hung LSP server must time out");
    assert!(
        matches!(hang_err, LeanError::Timeout(_)),
        "expected Timeout error, got {hang_err:?}"
    );
}
