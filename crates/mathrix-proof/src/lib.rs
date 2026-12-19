#![forbid(unsafe_code)]

//! Three-valued proof & decision engine (`GPL-3.0-or-later`, `#![forbid(unsafe_code)]`):
//! - **Layer 1 (`v0.4`):** [`decide`] / [`prove`] returning [`Verdict::Proven`],
//!   [`Verdict::Refuted`] with concrete counterexample, or honest [`Verdict::Unknown`].
//! - **Layer 2 (`v0.5`):** [`proof_check`] verifying structured line-by-line algebraic,
//!   inequality, induction, and 1D `ε-δ` proof notebooks.

mod layer1;
mod layer2;

pub use layer1::{decide, prove};
pub use layer2::{ProofCheckResult, StepCheck, proof_check};

use mathrix_ir::{
    Arena, BuiltinFn, CancelToken, DisplayOptions, EvalContext, ExprId, Func, Interrupted, Node,
    SymbolTable, to_display,
};
use mathrix_syntax::print_code;
use thiserror::Error;

/// Three-valued mathematical decision outcome (zero false positives).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Proven {
        method: String,
        certificate: Option<String>,
    },
    Refuted {
        method: String,
        counterexample: String,
    },
    Unknown {
        reason: String,
    },
}

impl Verdict {
    /// Human-readable one-line summary for worksheet & CLI display.
    pub fn summary(&self) -> String {
        match self {
            Self::Proven {
                method,
                certificate,
            } => match certificate {
                Some(cert) => format!("proven ({method}: {cert})"),
                None => format!("proven ({method})"),
            },
            Self::Refuted {
                method,
                counterexample,
            } => format!("refuted ({method}): counterexample {counterexample}"),
            Self::Unknown { reason } => format!("unknown ({reason})"),
        }
    }
}

/// Errors raised by `mathrix-proof`.
#[derive(Debug, Error)]
pub enum ProofError {
    #[error("proof argument error: {0}")]
    InvalidArg(String),
    #[error("interrupted: {0}")]
    Interrupted(#[from] Interrupted),
}

/// Evaluates embedded `decide(...)`, `prove(...)`, and `proof_check(...)` calls inside `expr`.
pub fn eval_proof_calls(
    arena: &mut Arena,
    syms: &SymbolTable,
    expr: ExprId,
    ctx: EvalContext,
    cancel: &CancelToken,
) -> Result<ExprId, ProofError> {
    if cancel.is_cancelled() {
        return Err(ProofError::Interrupted(Interrupted::Cancelled));
    }
    match arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Add(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_proof_calls(arena, syms, x, ctx, cancel)?);
            }
            Ok(arena.add(out)?)
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_proof_calls(arena, syms, x, ctx, cancel)?);
            }
            Ok(arena.mul(out)?)
        }
        Node::Pow(b, e) => {
            let nb = eval_proof_calls(arena, syms, b, ctx, cancel)?;
            let ne = eval_proof_calls(arena, syms, e, ctx, cancel)?;
            Ok(arena.pow(nb, ne)?)
        }
        Node::Rel(op, l, r) => {
            let nl = eval_proof_calls(arena, syms, l, ctx, cancel)?;
            let nr = eval_proof_calls(arena, syms, r, ctx, cancel)?;
            Ok(arena.rel(op, nl, nr)?)
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for &x in &entries {
                out.push(eval_proof_calls(arena, syms, x, ctx, cancel)?);
            }
            Ok(arena.matrix(rows, cols, out)?)
        }
        Node::Apply(Func::Builtin(BuiltinFn::Decide | BuiltinFn::Prove), args)
            if args.len() == 1 =>
        {
            let claim_str = if let Node::Str(s) = arena.get(args[0]) {
                s.to_string()
            } else {
                let d = to_display(arena, syms, args[0], &DisplayOptions::default());
                print_code(&d)
            };
            let v = decide(&claim_str, ctx, cancel);
            Ok(arena.str_lit(v.summary())?)
        }
        Node::Apply(Func::Builtin(BuiltinFn::ProofCheck), args) if args.len() == 1 => {
            let steps = extract_step_strings(arena, syms, args[0])?;
            let res = proof_check(&steps, ctx, cancel);
            Ok(arena.str_lit(res.verdict.summary())?)
        }
        Node::Apply(f, args) => {
            let mut out = Vec::with_capacity(args.len());
            for &a in &args {
                out.push(eval_proof_calls(arena, syms, a, ctx, cancel)?);
            }
            Ok(arena.intern(Node::Apply(f, out.into_boxed_slice()))?)
        }
    }
}

fn extract_step_strings(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
) -> Result<Vec<String>, ProofError> {
    let elem_to_str = |eid: ExprId| {
        if let Node::Str(s) = arena.get(eid) {
            s.to_string()
        } else {
            let d = to_display(arena, syms, eid, &DisplayOptions::default());
            print_code(&d)
        }
    };
    match arena.get(id) {
        Node::Matrix {
            rows: 1, entries, ..
        } => Ok(entries.iter().map(|&e| elem_to_str(e)).collect()),
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => {
            Ok(args.iter().map(|&e| elem_to_str(e)).collect())
        }
        Node::Str(s) => Ok(s
            .split(';')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect()),
        _ => Err(ProofError::InvalidArg(
            "proof_check expects a vector/list of step strings `[\"step1\", \"step2\", ...]`"
                .to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer1_decides_sets_logic_identities_and_inequalities_with_zero_false_positives() {
        let ctx = EvalContext::default();
        let cancel = CancelToken::new();

        // RealSet & Lebesgue measure
        assert!(matches!(
            decide("measure(fat_cantor(1/3)) = 2/3", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("is_compact(cantor)", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("is_closed(harmonic)", ctx, &cancel),
            Verdict::Refuted { .. }
        ));
        assert!(matches!(
            decide("is_g_delta(Q)", ctx, &cancel),
            Verdict::Refuted { .. }
        ));

        // Propositional logic
        assert!(matches!(
            decide("(p -> q) <-> (!p | q)", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("(p -> q) -> (q -> p)", ctx, &cancel),
            Verdict::Refuted { .. }
        ));

        // Algebraic identities & inequalities
        assert!(matches!(
            decide("x^2 - 1 = (x - 1)*(x + 1)", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("x^2 - 2*x + 2 > 0", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("x^4 + x^2 + 1 > 0", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        match decide("x^3 >= 0", ctx, &cancel) {
            Verdict::Refuted { counterexample, .. } => {
                assert!(counterexample.contains("x = -1"));
            }
            other => panic!("expected Refuted with x = -1, got {other:?}"),
        }
        assert!(matches!(
            decide("x^2 > 0", ctx, &cancel),
            Verdict::Refuted { .. }
        ));
    }

    #[test]
    fn layer2_proof_notebook_validates_chains_induction_and_eps_delta_and_catches_errors() {
        let ctx = EvalContext::default();
        let cancel = CancelToken::new();

        // 1. Valid algebraic + inequality chain.
        let good = proof_check(
            &[
                "x^2 - 2*x + 2".to_owned(),
                "(x - 1)^2 + 1".to_owned(),
                ">= 1".to_owned(),
            ],
            ctx,
            &cancel,
        );
        assert!(matches!(good.verdict, Verdict::Proven { .. }));
        assert_eq!(good.failed_step, None);

        // 2. Invalid step 2 (`(x + 1)^2` != `x^2 + 1`) caught with concrete counterexample!
        let bad = proof_check(
            &["(x + 1)^2".to_owned(), "x^2 + 1".to_owned()],
            ctx,
            &cancel,
        );
        assert_eq!(bad.failed_step, Some(2));
        assert!(matches!(bad.verdict, Verdict::Refuted { .. }));

        // 3. Induction proof for sum 1..n = n*(n+1)/2.
        let ind = proof_check(
            &[
                "base: 0*(0 + 1)/2 = 0".to_owned(),
                "step: (n + 1)*(n + 2)/2 - n*(n + 1)/2 = n + 1".to_owned(),
            ],
            ctx,
            &cancel,
        );
        assert!(matches!(ind.verdict, Verdict::Proven { .. }));

        // 4. Valid 1D ε-δ proof: lim_{x->1} (2*x + 3) = 5 with delta = eps/2.
        let ed_ok = proof_check(
            &["eps_delta: 2*x + 3, x, 1, 5, delta = eps/2".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(ed_ok.verdict, Verdict::Proven { .. }));

        // 5. Invalid 1D ε-δ proof: delta = eps is too big for slope 2!
        let ed_bad = proof_check(
            &["eps_delta: 2*x + 3, x, 1, 5, delta = eps".to_owned()],
            ctx,
            &cancel,
        );
        assert_eq!(ed_bad.failed_step, Some(1));
        assert!(matches!(ed_bad.verdict, Verdict::Refuted { .. }));
    }
}
