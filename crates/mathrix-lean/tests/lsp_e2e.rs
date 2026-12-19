#![forbid(unsafe_code)]

//! End-to-end Lean 4 LSP protocol test using a real child subprocess speaking raw
//! `Content-Length`-framed JSON-RPC 2.0 over OS stdio pipes (zero external dependencies).

use std::io::{self, BufReader, BufWriter};

use mathrix_lean::{
    LeanVerdict, emit_lean4_from_claim, read_lsp_message, verify_lean4_with_command,
    write_lsp_message,
};
use serde_json::{Value, json};

fn run_mock_server() {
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
                let uri = msg
                    .pointer("/params/textDocument/uri")
                    .and_then(Value::as_str)
                    .unwrap_or("file:///mathrix_check.lean");
                let text = msg
                    .pointer("/params/textDocument/text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let diagnostics = if text.contains("1 = 2") || text.contains("sorry") {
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
    if std::env::var("MATHRIX_MOCK_LEAN_LSP").ok().as_deref() == Some("1") {
        run_mock_server();
        return;
    }

    let exe = std::env::current_exe().expect("test binary path");
    let exe_str = exe.to_str().expect("valid UTF-8 path");
    let env = [("MATHRIX_MOCK_LEAN_LSP", "1")];

    // 1. Valid theorem -> Verified with zero diagnostics.
    let ok_src = emit_lean4_from_claim("two_plus_two", "2 + 2 = 4");
    let ok_rep =
        verify_lean4_with_command(exe_str, &[], &env, &ok_src).expect("mock LSP verified report");
    assert_eq!(ok_rep.verdict, LeanVerdict::Verified);
    assert!(ok_rep.diagnostics.is_empty());

    // 2. False theorem -> Refuted with structured Lean diagnostic.
    let bad_src = emit_lean4_from_claim("false_claim", "1 = 2");
    let bad_rep =
        verify_lean4_with_command(exe_str, &[], &env, &bad_src).expect("mock LSP refuted report");
    match bad_rep.verdict {
        LeanVerdict::Refuted { diagnostics } => {
            assert_eq!(diagnostics.len(), 1);
            assert!(diagnostics[0].message.contains("false"));
        }
        other => panic!("expected Refuted verdict, got {other:?}"),
    }
}
