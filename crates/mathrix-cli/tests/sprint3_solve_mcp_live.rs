#![forbid(unsafe_code)]

//! End-to-end Sprint 3 integration tests exercising the real `mathrix` binary:
//! - `mathrix solve` (linear, quadratic ascending roots, Real/Complex `complex_hint`, radical &
//!   rational extraneous root rejection, absolute value splits, inline `solve(...)`, EN/TR steps).
//! - `mathrix mcp` JSON-RPC 2.0 stdio lifecycle (`initialize`, `notifications/initialized`,
//!   `tools/list`, `mathrix_evaluate`, `mathrix_solve`, `mathrix_verify`, `mathrix_session`).
//! - Live GPUI IPC gate end-to-end (`mathrix_live_canvas` wrong-token rejection + valid-token
//!   `read_worksheet`, `append_cell`, `render_plot_scene` for `Curve2D` & `Polar2D`).

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use mathrix_mcp::{LiveGateConfig, LiveServer, generate_session_token};
use mathrix_proto::{LIVE_PROTOCOL_VERSION, LiveAction, LiveCellSummary, LiveResponse, SceneKind};
use serde_json::{Value, json};

fn mathrix_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mathrix"))
}

fn run_cli(args: &[&str]) -> (i32, Value, String) {
    let output = Command::new(mathrix_bin())
        .args(args)
        .output()
        .expect("failed to execute mathrix binary");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let json: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("invalid JSON stdout (exit={code}, err={e}):\nstdout:\n{stdout}\nstderr:\n{stderr}")
    });
    (code, json, stderr)
}

#[test]
fn cli_solve_quadratic_extraneous_complex_abs_and_inline() {
    // 1. Quadratic with ascending irrational roots + localized EN/TR steps.
    let (c1, j1, _) = run_cli(&[
        "solve",
        "x^2 - 4*x + 2 = 0",
        "--var",
        "x",
        "--steps",
        "student",
        "--lang",
        "en",
        "--json",
    ]);
    assert_eq!(c1, 0, "json={j1}");
    assert_eq!(j1["result"]["solve"]["kind"], "finite");
    let sols = j1["result"]["solve"]["solutions_code"]
        .as_array()
        .expect("solutions_code array");
    assert_eq!(sols.len(), 2);
    let decs = j1["result"]["solve"]["solutions_decimal"]
        .as_array()
        .expect("solutions_decimal array");
    let d0: f64 = decs[0].as_str().unwrap().parse().unwrap();
    let d1: f64 = decs[1].as_str().unwrap().parse().unwrap();
    assert!(d0 < d1, "roots must be sorted ascending: {d0} vs {d1}");
    assert!((d0 - (2.0 - 2.0_f64.sqrt())).abs() < 1e-12);
    assert!((d1 - (2.0 + 2.0_f64.sqrt())).abs() < 1e-12);
    let steps_en = j1["steps"].as_array().expect("en steps");
    assert!(!steps_en.is_empty());

    let (c1_tr, j1_tr, _) = run_cli(&[
        "solve",
        "x^2 - 4*x + 2 = 0",
        "--steps",
        "student",
        "--lang",
        "tr",
        "--json",
    ]);
    assert_eq!(c1_tr, 0, "json={j1_tr}");
    let steps_tr = j1_tr["steps"].as_array().expect("tr steps");
    assert_eq!(steps_en.len(), steps_tr.len());
    for (en, tr) in steps_en.iter().zip(steps_tr.iter()) {
        let we = en["why"].as_str().unwrap_or_default();
        let wt = tr["why"].as_str().unwrap_or_default();
        assert!(!we.contains('{') && !we.contains('}'), "bad EN why: {we}");
        assert!(!wt.contains('{') && !wt.contains('}'), "bad TR why: {wt}");
        assert_ne!(we, wt);
    }

    // 2. Negative discriminant: Real sets `complex_hint = true`; Complex returns `±i`.
    let (cr, jr, _) = run_cli(&["solve", "x^2 + 1 = 0", "--domain", "real", "--json"]);
    assert_eq!(cr, 0, "json={jr}");
    assert_eq!(jr["result"]["solve"]["kind"], "no_solution");
    assert_eq!(jr["result"]["solve"]["complex_hint"], true);

    let (cc, jc, _) = run_cli(&["solve", "x^2 + 1 = 0", "--domain", "complex", "--json"]);
    assert_eq!(cc, 0, "json={jc}");
    assert_eq!(jc["result"]["solve"]["kind"], "finite");
    assert_eq!(
        jc["result"]["solve"]["solutions_code"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // 3. Radical extraneous root rejection: `sqrt(x + 2) = x` -> only `x = 2`, rejects `-1`!
    let (crad, jrad, _) = run_cli(&["solve", "sqrt(x + 2) = x", "--json"]);
    assert_eq!(crad, 0, "json={jrad}");
    assert_eq!(jrad["result"]["solve"]["kind"], "finite");
    assert_eq!(jrad["result"]["solve"]["solutions_code"], json!(["2"]));
    assert_eq!(jrad["result"]["solve"]["extraneous_code"], json!(["-1"]));

    // 4. Rational extraneous root rejection: `x/(x - 1) = 1/(x - 1)` -> no solution, rejects `1`!
    let (crat, jrat, _) = run_cli(&["solve", "x/(x - 1) = 1/(x - 1)", "--json"]);
    assert_eq!(crat, 0, "json={jrat}");
    assert_eq!(jrat["result"]["solve"]["kind"], "no_solution");
    assert_eq!(jrat["result"]["solve"]["extraneous_code"], json!(["1"]));

    // 5. Absolute value split & negative RHS.
    let (cabs, jabs, _) = run_cli(&["solve", "abs(2*x - 3) = 5", "--json"]);
    assert_eq!(cabs, 0, "json={jabs}");
    assert_eq!(
        jabs["result"]["solve"]["solutions_code"],
        json!(["-1", "4"])
    );

    let (cabs_neg, jabs_neg, _) = run_cli(&["solve", "abs(x) = -2", "--json"]);
    assert_eq!(cabs_neg, 0, "json={jabs_neg}");
    assert_eq!(jabs_neg["result"]["solve"]["kind"], "no_solution");

    // 6. Inline `eval "solve(x^2 - 5*x + 6 = 0, x)"`.
    let (cinl, jinl, _) = run_cli(&["eval", "solve(x^2 - 5*x + 6 = 0, x)", "--json"]);
    assert_eq!(cinl, 0, "json={jinl}");
    assert_eq!(jinl["result"]["solve"]["solutions_code"], json!(["2", "3"]));
}

#[test]
fn cli_mcp_stdio_full_jsonrpc_and_live_ipc_end_to_end() {
    // 1. Start a real OS-enforced local Live IPC server (Named Pipe on Windows, UDS 0600 on Unix).
    let valid_token = generate_session_token().expect("256-bit token");
    let tag = format!(
        "mathrix-live-e2e-{}-{}",
        std::process::id(),
        &valid_token[..12]
    );
    #[cfg(windows)]
    let endpoint = format!(r"\\.\pipe\{tag}");
    #[cfg(unix)]
    let endpoint = format!("/tmp/{tag}/ipc.sock");

    let recorded_cells: Arc<Mutex<Vec<LiveCellSummary>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded_scenes: Arc<Mutex<Vec<(SceneKind, String)>>> = Arc::new(Mutex::new(Vec::new()));

    let cells_ref = Arc::clone(&recorded_cells);
    let scenes_ref = Arc::clone(&recorded_scenes);
    let handler = Arc::new(move |action: LiveAction, _client: &str| match action {
        LiveAction::ReadWorksheet => {
            let cells = cells_ref.lock().unwrap().clone();
            LiveResponse {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                applied: true,
                cells: Some(cells),
                ..LiveResponse::default()
            }
        }
        LiveAction::AppendCell { input_code } => {
            let mut g = cells_ref.lock().unwrap();
            let id = format!("ai-{}", g.len() + 1);
            g.push(LiveCellSummary {
                id: id.clone(),
                input_code,
                exact_code: None,
                decimal_guaranteed: None,
                ai_authored: true,
            });
            LiveResponse {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                applied: true,
                cell_id: Some(id),
                ..LiveResponse::default()
            }
        }
        LiveAction::RenderPlotScene { config } => {
            scenes_ref
                .lock()
                .unwrap()
                .push((config.kind, config.expr.clone()));
            LiveResponse {
                protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                applied: true,
                scene_id: Some(format!("{:?}", config.kind)),
                ..LiveResponse::default()
            }
        }
    });

    let gate_cfg = LiveGateConfig {
        enabled: true,
        read_worksheet: true,
        append_cell: true,
        render_plot_scene: true,
        token: valid_token.clone(),
        endpoint: endpoint.clone(),
        last_client: None,
    };
    let mut live_server = LiveServer::start(gate_cfg, handler).expect("start live IPC server");

    // 2. Spawn the real `mathrix mcp` stdio server!
    let mut child = Command::new(mathrix_bin())
        .args([
            "mcp",
            "--live-pipe",
            &endpoint,
            "--live-token",
            &valid_token,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mathrix mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    // initialize
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        })
    )
    .unwrap();
    stdin.flush().unwrap();
    let mut init_line = String::new();
    stdout.read_line(&mut init_line).unwrap();
    let init: Value = serde_json::from_str(&init_line).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "mathrix-mcp");

    // notifications/initialized (no response expected)
    writeln!(
        stdin,
        "{}",
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
    )
    .unwrap();
    stdin.flush().unwrap();

    let mut rpc = |req: Value| -> Value {
        let line = serde_json::to_string(&req).unwrap();
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
        let mut resp_line = String::new();
        stdout.read_line(&mut resp_line).unwrap();
        serde_json::from_str(&resp_line).unwrap_or_else(|e| {
            panic!("invalid JSON-RPC response ({e}): `{resp_line}`");
        })
    };

    // tools/list
    let list = rpc(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 5);

    // mathrix_evaluate (defaults strictly to rad + real)
    let eval_res = rpc(json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "mathrix_evaluate",
            "arguments": { "expr": "sqrt(8) + 2", "digits": 20 }
        }
    }));
    assert_eq!(eval_res["result"]["isError"], false);
    let eval_body: Value =
        serde_json::from_str(eval_res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(eval_body["context"]["angle_unit"], "rad");
    assert_eq!(eval_body["context"]["domain"], "real");
    assert_eq!(eval_body["result"]["exact_code"], "2 + 2*sqrt(2)");
    assert_eq!(
        eval_body["result"]["decimal_guaranteed"],
        "4.8284271247461900976"
    );

    // mathrix_solve (extraneous root check)
    let solve_res = rpc(json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "mathrix_solve",
            "arguments": { "equation": "sqrt(x + 2) = x", "var": "x" }
        }
    }));
    let solve_body: Value =
        serde_json::from_str(solve_res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        solve_body["result"]["solve"]["solutions_code"],
        json!(["2"])
    );
    assert_eq!(
        solve_body["result"]["solve"]["extraneous_code"],
        json!(["-1"])
    );

    // mathrix_verify (3-valued: proven / refuted / unknown)
    let ver_ok = rpc(json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": {
            "name": "mathrix_verify",
            "arguments": { "lhs": "(x+1)^2", "rhs": "x^2 + 2*x + 1" }
        }
    }));
    let ver_ok_body: Value =
        serde_json::from_str(ver_ok["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ver_ok_body["result"]["verdict"], "proven");

    let ver_ref = rpc(json!({
        "jsonrpc": "2.0",
        "id": 6,
        "method": "tools/call",
        "params": {
            "name": "mathrix_verify",
            "arguments": { "lhs": "sqrt(x^2)", "rhs": "x" }
        }
    }));
    let ver_ref_body: Value =
        serde_json::from_str(ver_ref["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ver_ref_body["result"]["verdict"], "refuted");

    // mathrix_session stateful vs stateless isolation
    let _ = rpc(json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "tools/call",
        "params": {
            "name": "mathrix_session",
            "arguments": { "action": "define", "session_id": "s1", "name": "k", "expr": "21" }
        }
    }));
    let eval_stateful = rpc(json!({
        "jsonrpc": "2.0",
        "id": 8,
        "method": "tools/call",
        "params": {
            "name": "mathrix_evaluate",
            "arguments": { "expr": "2*k", "session_id": "s1" }
        }
    }));
    let body_sf: Value = serde_json::from_str(
        eval_stateful["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body_sf["result"]["exact_code"], "42");

    let eval_stateless = rpc(json!({
        "jsonrpc": "2.0",
        "id": 9,
        "method": "tools/call",
        "params": {
            "name": "mathrix_evaluate",
            "arguments": { "expr": "2*k" }
        }
    }));
    let body_sl: Value = serde_json::from_str(
        eval_stateless["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body_sl["result"]["exact_code"], "2*k");

    // mathrix_live_canvas: WRONG token override MUST be rejected!
    let live_bad = rpc(json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": {
            "name": "mathrix_live_canvas",
            "arguments": {
                "action": "append_cell",
                "input_code": "1+1",
                "token": "0000000000000000000000000000000000000000000000000000000000000000"
            }
        }
    }));
    assert_eq!(live_bad["result"]["isError"], true);
    let bad_body: Value =
        serde_json::from_str(live_bad["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(bad_body["applied"], false);
    assert!(bad_body["permission_denied_reason"].is_string());

    // mathrix_live_canvas: VALID token `append_cell` + `render_plot_scene` (Curve2D & Polar2D) + `read_worksheet`!
    let live_append = rpc(json!({
        "jsonrpc": "2.0",
        "id": 11,
        "method": "tools/call",
        "params": {
            "name": "mathrix_live_canvas",
            "arguments": { "action": "append_cell", "input_code": "x^2 - 4*x + 2 = 0" }
        }
    }));
    assert_eq!(live_append["result"]["isError"], false);

    let live_plot2d = rpc(json!({
        "jsonrpc": "2.0",
        "id": 12,
        "method": "tools/call",
        "params": {
            "name": "mathrix_live_canvas",
            "arguments": { "action": "render_plot_scene", "scene_kind": "curve_2d", "expr": "1/(x - 1)" }
        }
    }));
    assert_eq!(live_plot2d["result"]["isError"], false);

    let live_polar = rpc(json!({
        "jsonrpc": "2.0",
        "id": 13,
        "method": "tools/call",
        "params": {
            "name": "mathrix_live_canvas",
            "arguments": { "action": "render_plot_scene", "scene_kind": "polar_2d", "expr": "r = 1 + cos(theta)" }
        }
    }));
    assert_eq!(live_polar["result"]["isError"], false);

    let live_read = rpc(json!({
        "jsonrpc": "2.0",
        "id": 14,
        "method": "tools/call",
        "params": {
            "name": "mathrix_live_canvas",
            "arguments": { "action": "read_worksheet" }
        }
    }));
    let read_body: Value =
        serde_json::from_str(live_read["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(read_body["applied"], true);
    let cells = read_body["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0]["input_code"], "x^2 - 4*x + 2 = 0");
    assert_eq!(cells[0]["ai_authored"], true);

    let scenes = recorded_scenes.lock().unwrap().clone();
    assert_eq!(
        scenes,
        vec![
            (SceneKind::Curve2D, "1/(x - 1)".to_owned()),
            (SceneKind::Polar2D, "r = 1 + cos(theta)".to_owned()),
        ]
    );

    drop(stdin);
    let status = child.wait().expect("wait mathrix mcp exit");
    assert!(status.success(), "mathrix mcp exited with {status}");
    live_server.shutdown();
}
