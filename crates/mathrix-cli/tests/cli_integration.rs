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
