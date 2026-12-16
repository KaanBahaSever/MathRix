#![forbid(unsafe_code)]

//! End-to-end verification that the standalone `mathrix-app` binary handles hidden
//! `worker --stdio` MXP1 subprocess mode cleanly (handshake, eval, diff, `build_id` guard).

use std::path::PathBuf;

use mathrix_proto::{ErrorKind, EvalOpts, Request, RequestBody, current_build_id};
use mathrix_worker::{Limits, WorkerHandle, WorkerKind};

fn app_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mathrix-app"))
}

#[test]
fn mathrix_app_binary_serves_standalone_worker_stdio_mode() {
    let mut handle = WorkerHandle::spawn_exe(
        app_bin(),
        WorkerKind::Interactive,
        Limits::default(),
        current_build_id(),
    )
    .expect("spawn mathrix-app worker --stdio");

    let eval_resp = handle.execute(
        Request {
            job_id: 1,
            session_rev: 0,
            body: RequestBody::Eval {
                input: "sqrt(8) + 2".to_owned(),
                opts: EvalOpts::default(),
            },
        },
        None,
    );
    let eval_res = eval_resp.result.expect("eval succeeded");
    assert_eq!(eval_res.exact_code, "2 + 2*sqrt(2)");
    assert_eq!(
        eval_res.decimal_guaranteed.as_deref(),
        Some("4.8284271247461900976")
    );

    let diff_resp = handle.execute(
        Request {
            job_id: 2,
            session_rev: 0,
            body: RequestBody::Diff {
                input: "x^3".to_owned(),
                var: "x".to_owned(),
                opts: EvalOpts::default(),
            },
        },
        None,
    );
    let diff_res = diff_resp.result.expect("diff succeeded");
    assert_eq!(diff_res.exact_code, "3*x^2");

    handle.shutdown();

    // Verify build_id mismatch refusal on `mathrix-app` worker binary too.
    let err = WorkerHandle::spawn_exe(
        app_bin(),
        WorkerKind::Interactive,
        Limits::default(),
        "0.0.0+wrong-app-build-id",
    )
    .expect_err("must reject build_id mismatch");
    assert_eq!(err.kind, ErrorKind::Internal);
    assert!(err.message.contains("build_id"));
}
