#![forbid(unsafe_code)]

//! Live golden-example verification suite: executes EVERY `Implemented` [`OpSpec`]'s golden
//! examples through the real `mathrix-worker` evaluator so the declarative registry can NEVER
//! drift out of sync with the engine.

use mathrix_ir::CancelToken;
use mathrix_proto::EvalOpts;
use mathrix_registry::{OP_SPECS, OpStatus};
use mathrix_worker::eval::{SessionState, run_eval};

#[test]
fn every_implemented_op_spec_golden_example_passes_worker_eval() {
    let mut verified_count = 0usize;
    let cancel = CancelToken::new();

    for spec in OP_SPECS {
        if spec.status != OpStatus::Implemented {
            continue;
        }
        for ex in spec.golden_examples {
            let mut state = SessionState::default();
            let res =
                run_eval(&mut state, ex.input, &EvalOpts::default(), &cancel).unwrap_or_else(|e| {
                    panic!("OpSpec `{}` input `{}` failed: {e:?}", spec.id, ex.input)
                });
            let exact_ok = res.exact_code.contains(ex.expected_exact_contains);
            let dec_ok = res
                .decimal_guaranteed
                .as_deref()
                .is_some_and(|d| d.contains(ex.expected_exact_contains));
            assert!(
                exact_ok || dec_ok,
                "OpSpec `{}` input `{}` expected exact_code `{}` or decimal `{:?}` to contain `{}`",
                spec.id,
                ex.input,
                res.exact_code,
                res.decimal_guaranteed,
                ex.expected_exact_contains
            );
            verified_count += 1;
        }
    }

    assert!(
        verified_count >= 25,
        "expected >= 25 verified golden examples across registry, got {verified_count}"
    );
}
