#![forbid(unsafe_code)]

//! Comprehensive end-to-end mathematical edge-case golden suite executing the real `mathrix`
//! binary across `--digits 40`, `--domain real|complex`, `--angle rad|deg`, `--lang en|tr`,
//! `--goal auto|expand|radicals`, `eval`, `verify`, and zero-OOM reciprocal huge powers.

use std::path::PathBuf;
use std::process::Command;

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
fn e2e_40_digit_guaranteed_decimals() {
    // sqrt(2) + sqrt(3) to 40 guaranteed significant digits.
    let (c1, j1, _) = run_cli(&["eval", "sqrt(2) + sqrt(3)", "--digits", "40", "--json"]);
    assert_eq!(c1, 0, "json={j1}");
    assert_eq!(
        j1["result"]["decimal_guaranteed"],
        "3.146264369941972342329135065715570445512"
    );

    // pi * e to 40 guaranteed significant digits.
    let (c2, j2, _) = run_cli(&["eval", "pi * e", "--digits", "40", "--json"]);
    assert_eq!(c2, 0, "json={j2}");
    assert_eq!(
        j2["result"]["decimal_guaranteed"],
        "8.539734222673567065463550869546574495035"
    );

    // sin(45°) = sqrt(2)/2 to 40 guaranteed significant digits.
    let (c3, j3, _) = run_cli(&["eval", "sin(45°)", "--digits", "40", "--json"]);
    assert_eq!(c3, 0, "json={j3}");
    assert_eq!(j3["result"]["exact_code"], "sqrt(2)/2");
    assert_eq!(
        j3["result"]["decimal_guaranteed"],
        "0.7071067811865475244008443621048490392848"
    );
}

#[test]
fn e2e_domain_angle_goal_and_localization_matrix() {
    // Real vs. Complex domain behavior.
    let (cr, jr, _) = run_cli(&["eval", "sqrt(-4)", "--domain", "real", "--json"]);
    assert_eq!(cr, 0, "json={jr}");
    assert_eq!(jr["result"]["exact_code"], "undefined");

    let (cc, jc, _) = run_cli(&["eval", "sqrt(-4)", "--domain", "complex", "--json"]);
    assert_eq!(cc, 0, "json={jc}");
    assert_ne!(jc["result"]["exact_code"], "undefined");

    let (cr27, jr27, _) = run_cli(&["eval", "(-27)^(2/3)", "--domain", "real", "--json"]);
    assert_eq!(cr27, 0, "json={jr27}");
    assert_eq!(jr27["result"]["exact_code"], "9");

    let (cc27, jc27, _) = run_cli(&["eval", "(-27)^(2/3)", "--domain", "complex", "--json"]);
    assert_eq!(cc27, 0, "json={jc27}");
    assert_ne!(jc27["result"]["exact_code"], "9");

    // Large prime square-root extraction & conjugate expansion goals.
    let (cp, jp, _) = run_cli(&["eval", "sqrt(2*10007^2)", "--goal", "auto", "--json"]);
    assert_eq!(cp, 0, "json={jp}");
    assert_eq!(jp["result"]["exact_code"], "10007*sqrt(2)");

    let (ce, je, _) = run_cli(&[
        "eval",
        "(sqrt(3)+sqrt(2))/(sqrt(3)-sqrt(2))",
        "--goal",
        "expand",
        "--json",
    ]);
    assert_eq!(ce, 0, "json={je}");
    assert_eq!(je["result"]["exact_code"], "5 + 2*sqrt(6)");

    let (cd, jd, _) = run_cli(&[
        "eval",
        "sqrt(9 - 4*sqrt(5))",
        "--goal",
        "radicals",
        "--digits",
        "10",
        "--json",
    ]);
    assert_eq!(cd, 0, "json={jd}");
    let dec = jd["result"]["decimal_guaranteed"]
        .as_str()
        .expect("decimal for sqrt(9 - 4*sqrt(5))");
    assert!(
        dec.starts_with("0.23606797"),
        "expected positive sqrt(5) - 2, got `{dec}`"
    );

    // Poles in deg and rad: tan(90) in deg & tan(90°) in rad -> undefined.
    let (ct1, jt1, _) = run_cli(&["eval", "tan(90)", "--angle", "deg", "--json"]);
    assert_eq!(ct1, 0, "json={jt1}");
    assert_eq!(jt1["result"]["exact_code"], "undefined");
    assert!(jt1["result"]["decimal_guaranteed"].is_null());

    let (ct2, jt2, _) = run_cli(&["eval", "tan(90°)", "--angle", "rad", "--json"]);
    assert_eq!(ct2, 0, "json={jt2}");
    assert_eq!(jt2["result"]["exact_code"], "undefined");

    // Localized EN & TR calculus steps have zero unresolved placeholders.
    let (cen, jen, _) = run_cli(&[
        "eval",
        "diff(x*ln(x) - x, x)",
        "--steps",
        "engineer",
        "--lang",
        "en",
        "--json",
    ]);
    let (ctr, jtr, _) = run_cli(&[
        "eval",
        "diff(x*ln(x) - x, x)",
        "--steps",
        "engineer",
        "--lang",
        "tr",
        "--json",
    ]);
    assert_eq!(cen, 0);
    assert_eq!(ctr, 0);
    assert_eq!(jen["result"]["exact_code"], "ln(x)");
    assert_eq!(jtr["result"]["exact_code"], "ln(x)");
    let steps_en = jen["steps"].as_array().expect("en steps");
    let steps_tr = jtr["steps"].as_array().expect("tr steps");
    assert!(!steps_en.is_empty());
    assert_eq!(steps_en.len(), steps_tr.len());
    for (se, st) in steps_en.iter().zip(steps_tr.iter()) {
        let we = se["why"].as_str().unwrap_or_default();
        let wt = st["why"].as_str().unwrap_or_default();
        assert!(!we.contains('{') && !we.contains('}'), "bad EN why: {we}");
        assert!(!wt.contains('{') && !wt.contains('}'), "bad TR why: {wt}");
        assert_ne!(we, wt);
    }
}

#[test]
fn e2e_verify_golden_identities_and_traps() {
    // 1. log(0.01) == -2 -> exit 0 (Proven), both two-arg (with negative literal!) and single-arg `==`.
    let (c1, j1, _) = run_cli(&["verify", "log(0.01)", "-2", "--json"]);
    assert_eq!(c1, 0, "log(0.01) == -2 must be proven: {j1}");
    assert_eq!(j1["result"]["verdict"], "proven");

    let (c1b, j1b, _) = run_cli(&["verify", "log(0.01) == -2", "--json"]);
    assert_eq!(c1b, 0, "single-arg log(0.01) == -2 must be proven: {j1b}");
    assert_eq!(j1b["result"]["verdict"], "proven");

    // 2. sqrt(5 - 2*sqrt(6)) == sqrt(3) - sqrt(2) (exit 0) vs sqrt(2) - sqrt(3) (exit 1).
    let (c2, j2, _) = run_cli(&[
        "verify",
        "sqrt(5 - 2*sqrt(6))",
        "sqrt(3) - sqrt(2)",
        "--json",
    ]);
    assert_eq!(c2, 0, "positive denest must be proven: {j2}");
    assert_eq!(j2["result"]["verdict"], "proven");

    let (c3, j3, _) = run_cli(&[
        "verify",
        "sqrt(5 - 2*sqrt(6))",
        "sqrt(2) - sqrt(3)",
        "--json",
    ]);
    assert_eq!(c3, 1, "negative denest must be refuted: {j3}");
    assert_eq!(j3["result"]["verdict"], "refuted");

    // 3. diff(x*ln(x) - x, x) == ln(x) -> exit 0 (Proven).
    let (c4, j4, _) = run_cli(&["verify", "diff(x*ln(x) - x, x)", "ln(x)", "--json"]);
    assert_eq!(c4, 0, "diff(x*ln(x)-x, x) == ln(x) must be proven: {j4}");
    assert_eq!(j4["result"]["verdict"], "proven");

    // 4. diff(sin(x)^2 + cos(x)^2, x) == 0 -> exact ASF cancellation (2*sin*cos - 2*sin*cos = 0) -> exit 0 (Proven)!
    let (c5, j5, _) = run_cli(&["verify", "diff(sin(x)^2 + cos(x)^2, x)", "0", "--json"]);
    assert_eq!(
        c5, 0,
        "diff(sin(x)^2 + cos(x)^2, x) == 0 must be proven: {j5}"
    );
    assert_eq!(j5["result"]["verdict"], "proven");

    // 5. Conjugate rationalization identity proven symbolically -> exit 0.
    let (c6, j6, _) = run_cli(&[
        "verify",
        "(sqrt(3) + sqrt(2)) / (sqrt(3) - sqrt(2))",
        "5 + 2*sqrt(6)",
        "--json",
    ]);
    assert_eq!(c6, 0, "conjugate identity must be proven: {j6}");
    assert_eq!(j6["result"]["verdict"], "proven");

    // 6. Negative-exponent huge power `2^(-(2^30))` -> instant reciprocal size estimate, zero OOM!
    let (c7, j7, _) = run_cli(&["eval", "2^(-(2^30))", "--json"]);
    assert_eq!(c7, 0, "2^(-(2^30)) must succeed without OOM: {j7}");
    assert_eq!(j7["ok"], true);
    assert_eq!(j7["result"]["size_estimate"]["digits"], 323_228_497_u64);
    assert_eq!(j7["result"]["size_estimate"]["is_reciprocal"], true);
    let leading = j7["result"]["size_estimate"]["leading"]
        .as_str()
        .unwrap_or_default();
    assert!(
        leading.starts_with("4.197157"),
        "unexpected leading `{leading}`"
    );
    assert!(j7["result"]["decimal_guaranteed"].is_null());
}

#[test]
fn e2e_opus_verification_soundness_and_cli_regressions() {
    // 1. Nested mixed `°` inside Degree-mode trig arguments scales bare terms once, never drops them.
    let (c1, j1, _) = run_cli(&["eval", "sin(2*(30° + 15))", "--angle", "deg", "--json"]);
    assert_eq!(c1, 0, "json={j1}");
    assert_eq!(j1["result"]["exact_code"], "1");

    let (c2, j2, _) = run_cli(&["eval", "sin((30° + 60)/2)", "--angle", "deg", "--json"]);
    assert_eq!(c2, 0, "json={j2}");
    assert_eq!(j2["result"]["exact_code"], "sqrt(2)/2");

    // 2. Complex-domain `(-1)^(1/3)` & `(-8)^(1/3)` MUST NOT emit real-branch decimals (-1 / -2)!
    let (cc1, jc1, _) = run_cli(&["eval", "(-1)^(1/3)", "--domain", "complex", "--json"]);
    assert_eq!(cc1, 0, "json={jc1}");
    assert!(
        jc1["result"]["decimal_guaranteed"].is_null(),
        "Complex (-1)^(1/3) must not emit real-branch -1 decimal: {jc1}"
    );

    let (cc8, jc8, _) = run_cli(&["eval", "(-8)^(1/3)", "--domain", "complex", "--json"]);
    assert_eq!(cc8, 0, "json={jc8}");
    assert!(
        jc8["result"]["decimal_guaranteed"].is_null(),
        "Complex (-8)^(1/3) must not emit real-branch -2 decimal: {jc8}"
    );

    // Real-domain `(-8)^(1/3)` still yields exact `-2` and decimal `-2`.
    let (cr8, jr8, _) = run_cli(&["eval", "(-8)^(1/3)", "--domain", "real", "--json"]);
    assert_eq!(cr8, 0, "json={jr8}");
    assert_eq!(jr8["result"]["exact_code"], "-2");

    // 3. Domain-restricted identities MUST return `unsupported`, NEVER unconditional `all_reals`!
    for eq in [
        "ln(x) = ln(x)",
        "0*ln(x) = 0",
        "x^0 = 1",
        "tan(x) - tan(x) = 0",
        "x^(1/4) - x^(1/4) = 0",
    ] {
        let (cs, js, _) = run_cli(&["solve", eq, "--json"]);
        assert_eq!(cs, 0, "solve `{eq}` failed: {js}");
        assert_eq!(
            js["result"]["solve"]["kind"], "unsupported",
            "domain-restricted `{eq}` must never return all_reals: {js}"
        );
    }

    // 4. Verify domain-assumption honesty: `0*ln(x) == 0` and `tan(x) - tan(x) == 0` must NOT
    //    claim unconditional `proven` in Real mode, while recording assumptions!
    for (lhs, rhs) in [("0*ln(x)", "0"), ("tan(x) - tan(x)", "0")] {
        let (cv, jv, _) = run_cli(&["verify", lhs, rhs, "--json"]);
        assert_ne!(
            cv, 0,
            "`{lhs} == {rhs}` must not be unconditional Proven: {jv}"
        );
        assert_eq!(jv["result"]["verdict"], "unknown");
        let assumps = jv["context"]["assumptions"]
            .as_array()
            .expect("assumptions array");
        assert!(
            !assumps.is_empty(),
            "expected recorded domain assumptions for `{lhs} == {rhs}`: {jv}"
        );
    }

    // 5. CLI leading-hyphen expressions work cleanly without `--`, while unknown `--flags` fail!
    let (ch1, jh1, _) = run_cli(&["eval", "-2^2", "--json"]);
    assert_eq!(ch1, 0, "eval -2^2 failed: {jh1}");
    assert_eq!(jh1["result"]["exact_code"], "-4");

    let (ch2, jh2, _) = run_cli(&["eval", "-x^2", "--json"]);
    assert_eq!(ch2, 0, "eval -x^2 failed: {jh2}");
    assert_eq!(jh2["result"]["exact_code"], "-x^2");

    let (chs, jhs, _) = run_cli(&["solve", "-x^2 + 4 = 0", "--json"]);
    assert_eq!(chs, 0, "solve -x^2 + 4 = 0 failed: {jhs}");
    assert_eq!(jhs["result"]["solve"]["kind"], "finite");

    let bogus = Command::new(mathrix_bin())
        .args(["eval", "--bogus-flag", "1+1"])
        .output()
        .expect("spawn mathrix with bogus flag");
    assert!(
        !bogus.status.success(),
        "unknown `--bogus-flag` must be rejected by CLI"
    );

    // 6. Human-readable CLI output prints `assuming:` when assumptions are present!
    let solve_human = Command::new(mathrix_bin())
        .args(["solve", "x^2 = a"])
        .output()
        .expect("spawn mathrix solve human");
    assert!(solve_human.status.success());
    let stdout_human = String::from_utf8_lossy(&solve_human.stdout);
    assert!(
        stdout_human.contains("assuming:") && stdout_human.contains("4*a >= 0"),
        "expected `assuming: ... 4*a >= 0` in human solve output, got:\n{stdout_human}"
    );
}
