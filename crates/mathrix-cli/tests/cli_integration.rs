#![forbid(unsafe_code)]

//! End-to-end integration tests for the multi-call `mathrix` binary (`eval`, `verify`,
//! `worker --stdio`), covering Sprint 1 Contract v1.1 §9 `DoD` criteria.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use mathrix_proto::{
    ErrorKind, EvalOpts, GoalDto, Request, RequestBody, SessionLogDto, current_build_id,
};
use mathrix_worker::{Limits, Supervisor, WorkerHandle, WorkerKind};
use serde_json::Value;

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
fn eval_sqrt8_plus_2_exact_and_20_digits() {
    let (code, json, _) = run_cli(&["eval", "sqrt(8)+2", "--digits", "20", "--json"]);
    assert_eq!(code, 0, "json={json}");
    assert_eq!(json["schema_version"], "1.0");
    assert_eq!(json["ok"], true);
    assert_eq!(json["result"]["exact_code"], "2 + 2*sqrt(2)");
    assert_eq!(
        json["result"]["decimal_guaranteed"],
        "4.8284271247461900976"
    );
}

#[test]
fn eval_sin_30_degree_explicit_and_angle_flag_no_double_scale() {
    // Explicit `°` under default radian mode.
    let (code1, json1, _) = run_cli(&["eval", "sin(30°)", "--json"]);
    assert_eq!(code1, 0, "json={json1}");
    assert_eq!(json1["result"]["exact_code"], "1/2");
    assert_eq!(
        json1["result"]["decimal_guaranteed"],
        "0.50000000000000000000"
    );

    // Bare `30` under `--angle deg`.
    let (code2, json2, _) = run_cli(&["eval", "sin(30)", "--angle", "deg", "--json"]);
    assert_eq!(code2, 0, "json={json2}");
    assert_eq!(json2["result"]["exact_code"], "1/2");

    // Explicit `°` under `--angle deg` must NOT double-scale!
    let (code3, json3, _) = run_cli(&["eval", "sin(30°)", "--angle", "deg", "--json"]);
    assert_eq!(code3, 0, "json={json3}");
    assert_eq!(json3["result"]["exact_code"], "1/2");
}

#[test]
fn eval_expand_binomial_and_steps_en_tr() {
    let (code, json, _) = run_cli(&["eval", "(x+1)^2", "--goal", "expand", "--json"]);
    assert_eq!(code, 0, "json={json}");
    let exact = json["result"]["exact_code"].as_str().unwrap_or_default();
    assert!(
        exact.contains("x^2") && exact.contains("2*x") && exact.contains('1'),
        "unexpected expanded form: `{exact}`"
    );

    let (code_en, json_en, _) = run_cli(&[
        "eval",
        "sqrt(8)+2",
        "--steps",
        "student",
        "--lang",
        "en",
        "--json",
    ]);
    let (code_tr, json_tr, _) = run_cli(&[
        "eval",
        "sqrt(8)+2",
        "--steps",
        "student",
        "--lang",
        "tr",
        "--json",
    ]);
    assert_eq!(code_en, 0);
    assert_eq!(code_tr, 0);
    let steps_en = json_en["steps"].as_array().expect("steps array en");
    let steps_tr = json_tr["steps"].as_array().expect("steps array tr");
    assert!(!steps_en.is_empty(), "expected non-empty English steps");
    assert_eq!(steps_en.len(), steps_tr.len());
    assert_ne!(
        steps_en[0]["why"], steps_tr[0]["why"],
        "expected distinct en/tr localized step prose"
    );
}

#[test]
fn eval_huge_power_zero_oom_size_estimate() {
    let (code, json, _) = run_cli(&["eval", "2^(2^30)", "--json"]);
    assert_eq!(code, 0, "json={json}");
    assert_eq!(json["ok"], true);
    assert_eq!(json["result"]["size_estimate"]["digits"], 323_228_497_u64);
    let leading = json["result"]["size_estimate"]["leading"]
        .as_str()
        .unwrap_or_default();
    assert!(
        leading.starts_with("4.1971"),
        "expected leading digits starting with 4.1971, got `{leading}`"
    );
    assert!(
        json["result"]["decimal_guaranteed"].is_null(),
        "huge power must not materialize decimal string"
    );
}

#[test]
fn verify_proven_refuted_unknown_and_syntax_exit_codes() {
    // Exit 0: Proven
    let (c0, j0, _) = run_cli(&["verify", "(x+1)^2", "x^2+2*x+1", "--json"]);
    assert_eq!(c0, 0, "json={j0}");
    assert_eq!(j0["result"]["verdict"], "proven");
    assert_eq!(j0["result"]["zero_equiv"], "true");
    assert_eq!(j0["verification"]["status"], "proven");

    // Exit 1: Refuted with counterexample
    let (c1, j1, _) = run_cli(&["verify", "x^2", "x", "--json"]);
    assert_eq!(c1, 1, "json={j1}");
    assert_eq!(j1["result"]["verdict"], "refuted");
    assert_eq!(j1["result"]["zero_equiv"], "false");
    let ce = j1["result"]["counterexample"]
        .as_str()
        .expect("counterexample string");
    assert!(ce.contains("x = "), "unexpected counterexample: `{ce}`");

    // Exit 2: Honest Unknown (numerically consistent across 8 rational points)
    let (c2, j2, _) = run_cli(&["verify", "sin(x)^2 + cos(x)^2", "1", "--json"]);
    assert_eq!(c2, 2, "json={j2}");
    assert_eq!(j2["result"]["verdict"], "unknown");
    assert_eq!(j2["result"]["zero_equiv"], "unknown");
    assert_eq!(j2["verification"]["status"], "numerically_consistent");

    // Exit 3: Syntax error
    let (c3, j3, _) = run_cli(&["eval", "1 +", "--json"]);
    assert_eq!(c3, 3, "json={j3}");
    assert_eq!(j3["ok"], false);
    assert_eq!(j3["error"]["kind"], "syntax");
}

#[test]
fn worker_handshake_refuses_build_id_mismatch() {
    let err = WorkerHandle::spawn_exe(
        mathrix_bin(),
        WorkerKind::Interactive,
        Limits::default(),
        "0.0.0+mismatched-test-build",
    )
    .expect_err("worker must reject mismatched build_id");
    assert_eq!(err.kind, ErrorKind::Internal);
    assert!(
        err.message.contains("build_id"),
        "expected build_id error message, got: {}",
        err.message
    );
}

#[test]
fn worker_cancels_heavy_job_under_150ms_and_supervisor_replays_session() {
    let limits = Limits {
        mem_mib: 512,
        timeout: Duration::from_secs(10),
    };
    let mut handle =
        WorkerHandle::spawn_exe(mathrix_bin(), WorkerKind::Heavy, limits, current_build_id())
            .expect("spawn worker");

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let trigger_flag = Arc::clone(&cancel_flag);
    let cancel_sender = handle.cancel_sender();
    let cancel_time = Arc::new(std::sync::Mutex::new(None::<Instant>));
    let cancel_time_clone = Arc::clone(&cancel_time);

    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(25));
        *cancel_time_clone.lock().unwrap() = Some(Instant::now());
        trigger_flag.store(true, Ordering::Release);
        let _ = cancel_sender.cancel(1);
    });

    let req = Request {
        job_id: 1,
        session_rev: 0,
        body: RequestBody::Eval {
            input: "(a+b+c+d+e+f)^8".to_owned(),
            opts: EvalOpts {
                goal: GoalDto::Expand,
                ..EvalOpts::default()
            },
        },
    };
    let resp = handle.execute(req, Some(&cancel_flag));
    trigger.join().unwrap();

    let elapsed_after_cancel = cancel_time
        .lock()
        .unwrap()
        .map(|t0| t0.elapsed())
        .unwrap_or_default();
    let err = resp
        .result
        .expect_err("heavy expansion should be cancelled");
    assert_eq!(err.kind, ErrorKind::Cancelled);
    assert!(
        elapsed_after_cancel < Duration::from_millis(150),
        "cancellation latency exceeded 150 ms: {elapsed_after_cancel:?}"
    );

    // Also verify Supervisor warm-standby + SessionLogDto replay after worker replacement.
    let mut sup = Supervisor::start_exe(mathrix_bin(), WorkerKind::Interactive, limits, true)
        .expect("start supervisor");
    sup.set_session(SessionLogDto {
        session_rev: 1,
        definitions: vec![("k".to_owned(), "21".to_owned())],
        ..SessionLogDto::default()
    })
    .expect("set session");
    let res = sup
        .run(
            RequestBody::Eval {
                input: "2*k".to_owned(),
                opts: EvalOpts::default(),
            },
            None,
        )
        .result
        .expect("eval with session definition");
    assert_eq!(res.exact_code, "42");
}

#[test]
fn worker_memory_limit_maps_to_memory_limit_error_and_exit_4() {
    // `2^(2^25)` is 32 Mbit (~4 MiB integer, below the 64 Mbit symbolic guard), so attempting to
    // fold it inside a worker constrained to `--mem 2` MiB deterministically triggers `CountingAlloc`
    // immediate `_exit(42)` -> `ErrorKind::MemoryLimit` -> CLI exit code 4.
    let (code, json, _) = run_cli(&["eval", "2^(2^25)", "--mem", "2", "--json"]);
    assert_eq!(code, 4, "expected exit code 4 (MemoryLimit), json={json}");
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["kind"], "memory_limit");
}

#[test]
fn sprint2_calculus_diff_verify_degree_hint_and_polar_slope() {
    // Symbolic differentiation with Turkish pedagogical steps.
    let (code, json, _) = run_cli(&[
        "eval",
        "diff(x^3 * sin(x), x)",
        "--steps",
        "student",
        "--lang",
        "tr",
        "--json",
    ]);
    assert_eq!(code, 0, "json={json}");
    let exact = json["result"]["exact_code"].as_str().unwrap_or_default();
    assert!(
        exact.contains("cos(x)") && exact.contains("sin(x)") && exact.contains("x^2"),
        "unexpected derivative of x^3*sin(x): `{exact}`"
    );
    let steps = json["steps"].as_array().expect("steps array");
    assert!(
        !steps.is_empty(),
        "expected non-empty Turkish calculus steps"
    );

    // Verify symbolic differentiation identities directly -> exit 0 (Proven).
    let (v1, j1, _) = run_cli(&["verify", "diff(x^3, x)", "3*x^2", "--json"]);
    assert_eq!(v1, 0, "json={j1}");
    assert_eq!(j1["result"]["verdict"], "proven");

    let (v2, j2, _) = run_cli(&["verify", "diff(sin(x^2), x)", "2*x*cos(x^2)", "--json"]);
    assert_eq!(v2, 0, "json={j2}");
    assert_eq!(j2["result"]["verdict"], "proven");

    // Degree mode calculus includes pi/180 chain factor and emits calm DegreeCalculusHint.
    let (cd, jd, _) = run_cli(&["eval", "diff(sin(x), x)", "--angle", "deg", "--json"]);
    assert_eq!(cd, 0, "json={jd}");
    let deg_exact = jd["result"]["exact_code"].as_str().unwrap_or_default();
    assert!(
        deg_exact.contains("180") && deg_exact.contains("pi"),
        "expected pi/180 factor in degree mode diff(sin(x), x), got `{deg_exact}`"
    );
    let diags = jd["diagnostics"].as_array().expect("diagnostics array");
    assert!(
        diags.iter().any(|d| d["code"] == "DegreeCalculusHint"),
        "expected DegreeCalculusHint diagnostic, got {diags:?}"
    );

    // Plain degree-mode trig (non-calculus) must NOT emit DegreeCalculusHint!
    let (cp_trig, jp_trig, _) = run_cli(&["eval", "sin(x)", "--angle", "deg", "--json"]);
    assert_eq!(cp_trig, 0, "json={jp_trig}");
    let trig_diags = jp_trig["diagnostics"]
        .as_array()
        .expect("diagnostics array");
    assert!(
        !trig_diags.iter().any(|d| d["code"] == "DegreeCalculusHint"),
        "plain sin(x) in degree mode must not emit DegreeCalculusHint: {trig_diags:?}"
    );

    // Polar tangent slope `dy/dx` for cardioid `r = 1 + cos(theta)`.
    let (cp, jp, _) = run_cli(&["eval", "polar_slope(1 + cos(theta), theta)", "--json"]);
    assert_eq!(cp, 0, "json={jp}");
    let slope = jp["result"]["exact_code"].as_str().unwrap_or_default();
    assert!(
        slope.contains("sin(theta)") && slope.contains("cos(theta)"),
        "unexpected polar slope for cardioid: `{slope}`"
    );
}

#[test]
fn qa_verify_soundness_traps() {
    // 1. sqrt(x^2) == x MUST be False (exit 1) with a negative counterexample!
    let (c, j, _) = run_cli(&["verify", "sqrt(x^2)", "x", "--json"]);
    assert_eq!(c, 1, "sqrt(x^2) == x must be refuted: {j}");
    assert_eq!(j["result"]["verdict"], "refuted");

    // 2. diff(log(x), x) == 1/x MUST be False (log is base 10!); diff(ln(x), x) == 1/x MUST be True!
    let (c_log, j_log, _) = run_cli(&["verify", "diff(log(x), x)", "1/x", "--json"]);
    assert_eq!(c_log, 1, "diff(log(x), x) == 1/x must be refuted: {j_log}");
    let (c_ln, j_ln, _) = run_cli(&["verify", "diff(ln(x), x)", "1/x", "--json"]);
    assert_eq!(c_ln, 0, "diff(ln(x), x) == 1/x must be proven: {j_ln}");

    // 3. Radical denesting sign correctness: sqrt(3 - 2*sqrt(2)) == sqrt(2) - 1 (POSITIVE!), NOT 1 - sqrt(2)!
    let (c_den_ok, j_den_ok, _) =
        run_cli(&["verify", "sqrt(3 - 2*sqrt(2))", "sqrt(2) - 1", "--json"]);
    assert_eq!(c_den_ok, 0, "positive denest must be proven: {j_den_ok}");
    let (c_den_bad, j_den_bad, _) =
        run_cli(&["verify", "sqrt(3 - 2*sqrt(2))", "1 - sqrt(2)", "--json"]);
    assert_eq!(c_den_bad, 1, "negative denest must be refuted: {j_den_bad}");

    // 4. Undefined expressions: `1/0 == 0` MUST NEVER be Proven (exit 0)!
    let (c_undef, j_undef, _) = run_cli(&["verify", "1/0", "0", "--json"]);
    assert_ne!(c_undef, 0, "1/0 == 0 must never be proven: {j_undef}");

    // 5. Angle modes: sin(30) == 1/2 is True in deg, False in rad; sin(30°) == 1/2 is True in both!
    let (c_deg, j_deg, _) = run_cli(&["verify", "sin(30)", "1/2", "--angle", "deg", "--json"]);
    assert_eq!(c_deg, 0, "sin(30) deg must be proven: {j_deg}");
    let (c_rad, j_rad, _) = run_cli(&["verify", "sin(30)", "1/2", "--angle", "rad", "--json"]);
    assert_eq!(c_rad, 1, "sin(30) rad must be refuted: {j_rad}");
    let (c_exp_rad, j_exp_rad, _) =
        run_cli(&["verify", "sin(30°)", "1/2", "--angle", "rad", "--json"]);
    assert_eq!(c_exp_rad, 0, "sin(30°) rad must be proven: {j_exp_rad}");
    let (c_exp_deg, j_exp_deg, _) =
        run_cli(&["verify", "sin(30°)", "1/2", "--angle", "deg", "--json"]);
    assert_eq!(c_exp_deg, 0, "sin(30°) deg must be proven: {j_exp_deg}");
}

#[test]
fn cli_export_expression_and_worksheet_formats() {
    let run_raw = |args: &[&str]| -> (i32, String, String) {
        let out = std::process::Command::new(mathrix_bin())
            .args(args)
            .output()
            .expect("spawn mathrix export");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    let (c_tex, out_tex, err_tex) =
        run_raw(&["export", "(sqrt(2) + sqrt(6)) / 4", "--format", "latex"]);
    assert_eq!(c_tex, 0, "latex export failed: {err_tex}");
    assert!(out_tex.contains(r"\frac") && out_tex.contains(r"\sqrt"));

    let (c_typ, out_typ, err_typ) = run_raw(&["export", "comb(n, k)", "--format", "typst"]);
    assert_eq!(c_typ, 0, "typst export failed: {err_typ}");
    assert_eq!(out_typ.trim(), "binom(n, k)");

    let (c_html, out_html, err_html) = run_raw(&["export", "sqrt(8) + 2", "--format", "html"]);
    assert_eq!(c_html, 0, "html export failed: {err_html}");
    assert!(out_html.contains("<math ") && out_html.contains("<msqrt>"));

    let (c_svg, out_svg, err_svg) = run_raw(&["export", "x^2 + 1", "--format", "svg"]);
    assert_eq!(c_svg, 0, "svg export failed: {err_svg}");
    assert!(out_svg.starts_with("<svg ") && out_svg.trim_end().ends_with("</svg>"));

    let (c_csv, out_csv, err_csv) = run_raw(&["export", "x^2", "--format", "csv"]);
    assert_eq!(c_csv, 0, "csv export failed: {err_csv}");
    assert!(out_csv.starts_with("x,y\n") && out_csv.lines().count() > 50);

    // Export a `.mathrix` worksheet file to Markdown via `--out`
    let tmp_dir = std::env::temp_dir();
    let in_path = tmp_dir.join(format!("mathrix_cli_export_{}.mathrix", std::process::id()));
    let out_path = tmp_dir.join(format!("mathrix_cli_export_{}.md", std::process::id()));
    let doc = mathrix_proto::WorksheetDoc {
        title: "CLI Export Check".to_owned(),
        cells: vec![mathrix_proto::WorksheetCellDto {
            id: "c1".to_owned(),
            kind: mathrix_proto::CellKindDto::Math,
            input_code: "comb(10, 3)".to_owned(),
            ..mathrix_proto::WorksheetCellDto::default()
        }],
        ..mathrix_proto::WorksheetDoc::default()
    };
    std::fs::write(&in_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    let (c_ws, _, err_ws) = run_raw(&[
        "export",
        in_path.to_str().unwrap(),
        "--format",
        "markdown",
        "--out",
        out_path.to_str().unwrap(),
    ]);
    assert_eq!(c_ws, 0, "worksheet export failed: {err_ws}");
    let md = std::fs::read_to_string(&out_path).unwrap();
    assert!(md.contains("# CLI Export Check") && md.contains(r"\binom{10}{3}"));
    let _ = std::fs::remove_file(&in_path);
    let _ = std::fs::remove_file(&out_path);
}

#[test]
fn qa_five_rapid_cancel_cycles_on_supervisor_preserve_session_replay() {
    let limits = Limits {
        mem_mib: 512,
        timeout: Duration::from_secs(10),
    };
    let mut sup = Supervisor::start_exe(mathrix_bin(), WorkerKind::Interactive, limits, true)
        .expect("start supervisor");
    sup.set_session(SessionLogDto {
        session_rev: 1,
        definitions: vec![("m".to_owned(), "7".to_owned())],
        assumptions: vec!["x > 0".to_owned()],
        ..SessionLogDto::default()
    })
    .expect("set session");

    for cycle in 0..5_u32 {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let trigger = Arc::clone(&cancel_flag);
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(15));
            trigger.store(true, Ordering::Release);
        });
        let resp = sup.run(
            RequestBody::Eval {
                input: "(a+b+c+d+e+f)^8".to_owned(),
                opts: EvalOpts {
                    goal: GoalDto::Expand,
                    ..EvalOpts::default()
                },
            },
            Some(&cancel_flag),
        );
        t.join().unwrap();
        let err = match resp.result {
            Err(e) => e,
            Ok(r) => panic!("cycle {cycle} heavy expand should cancel, got {r:?}"),
        };
        assert_eq!(err.kind, ErrorKind::Cancelled);

        // Immediately verify warm standby recovered cleanly and replayed `m = 7`!
        let check = sup
            .run(
                RequestBody::Eval {
                    input: "6 * m".to_owned(),
                    opts: EvalOpts::default(),
                },
                None,
            )
            .result
            .unwrap_or_else(|e| panic!("cycle {cycle} recovery eval failed: {e:?}"));
        assert_eq!(check.exact_code, "42");
    }
}

#[test]
fn qa_timeout_ms_and_cli_error_resilience() {
    // Hard timeout enforcement maps cleanly to ErrorKind::Timeout and exit code 4.
    let (c_to, j_to, _) = run_cli(&[
        "eval",
        "(a+b+c+d+e+f)^8",
        "--goal",
        "expand",
        "--timeout-ms",
        "40",
        "--json",
    ]);
    assert_eq!(c_to, 4, "expected timeout exit 4: {j_to}");
    assert_eq!(j_to["error"]["kind"], "timeout");

    // Empty input -> syntax error exit 3 (zero panic).
    let (c_empty, j_empty, _) = run_cli(&["eval", "", "--json"]);
    assert_eq!(c_empty, 3, "empty input must be exit 3: {j_empty}");
    assert_eq!(j_empty["error"]["kind"], "syntax");

    // Unknown flag -> non-zero clap error (never panics).
    let bad_flag = Command::new(mathrix_bin())
        .args(["eval", "1+1", "--nonexistent-flag"])
        .output()
        .expect("spawn mathrix");
    assert!(!bad_flag.status.success());

    // Deeply nested input (600 parens) -> clean result or clean exit 3, NEVER stack overflow!
    let deep = format!("{}1{}", "(".repeat(600), ")".repeat(600));
    let (c_deep, j_deep, _) = run_cli(&["eval", &deep, "--json"]);
    assert!(
        c_deep == 0 || c_deep == 3,
        "deeply nested input must not crash/abort (exit={c_deep}): {j_deep}"
    );
}
