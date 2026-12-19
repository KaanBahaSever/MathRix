#![forbid(unsafe_code)]

//! Reusable pure-Rust Lean 4 theorem emitter and external Lean 4 LSP client (`MIT OR Apache-2.0`).
//!
//! Designed as MathRix's **15th permissive infrastructure crate**:
//! - Emits valid Lean 4 theorem source from CoreIR expressions or claim strings
//!   ([`emit_lean4_expr`], [`emit_lean4_theorem`], [`emit_lean4_from_claim`]).
//! - Speaks standard JSON-RPC 2.0 `Content-Length`-framed LSP over stdio to an external
//!   `lean --server` process ([`LeanLspClient`], [`verify_lean4_source`]).
//! - Never fakes proof verification when a local `lean` binary is absent: always returns honest
//!   [`LeanVerdict::BackendUnavailable`] alongside the generated Lean 4 source code.

mod emit;
mod lsp;

pub use emit::{
    emit_lean4_expr, emit_lean4_from_claim, emit_lean4_theorem, validate_lean4_source_safe,
};
pub use lsp::{
    DEFAULT_LSP_TIMEOUT, LeanCheckReport, LeanDiagnostic, LeanLspClient, LeanStatus, LeanVerdict,
    probe_lean_binary, read_lsp_message, verify_lean4_source, verify_lean4_with_command,
    verify_lean4_with_command_timeout, write_lsp_message,
};

use mathrix_ir::{Arena, BuiltinFn, CancelToken, ExprId, Func, Interrupted, Node, SymbolTable};
use thiserror::Error;

/// Errors raised by `mathrix-lean`.
#[derive(Debug, Error)]
pub enum LeanError {
    #[error("invalid or unsafe Lean 4 claim: {0}")]
    InvalidClaim(String),
    #[error("Lean backend unavailable: {0}")]
    Unavailable(String),
    #[error("Lean LSP protocol error: {0}")]
    Protocol(String),
    #[error("Lean LSP verification timed out after {0} ms")]
    Timeout(u64),
    #[error("Lean LSP I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("interrupted: {0}")]
    Interrupted(#[from] Interrupted),
}

/// Evaluates embedded `lean_emit(...)` and `lean_verify(...)` calls inside `expr`.
pub fn eval_lean_calls(
    arena: &mut Arena,
    syms: &SymbolTable,
    expr: ExprId,
    cancel: &CancelToken,
) -> Result<ExprId, LeanError> {
    if cancel.is_cancelled() {
        return Err(LeanError::Interrupted(Interrupted::Cancelled));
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
                out.push(eval_lean_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.add(out)?)
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_lean_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.mul(out)?)
        }
        Node::Pow(b, e) => {
            let nb = eval_lean_calls(arena, syms, b, cancel)?;
            let ne = eval_lean_calls(arena, syms, e, cancel)?;
            Ok(arena.pow(nb, ne)?)
        }
        Node::Rel(op, l, r) => {
            let nl = eval_lean_calls(arena, syms, l, cancel)?;
            let nr = eval_lean_calls(arena, syms, r, cancel)?;
            Ok(arena.rel(op, nl, nr)?)
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for &x in &entries {
                out.push(eval_lean_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.matrix(rows, cols, out)?)
        }
        Node::Apply(Func::Builtin(BuiltinFn::LeanEmit), args)
            if args.len() == 1 || args.len() == 2 =>
        {
            let name = if args.len() == 2 {
                extract_name(arena, syms, args[1])
            } else {
                "mathrix_claim".to_owned()
            };
            let src = match arena.get(args[0]) {
                Node::Str(s) => emit_lean4_from_claim(&name, s)?,
                _ => emit_lean4_theorem(&name, arena, syms, args[0], None),
            };
            Ok(arena.str_lit(src.trim_end())?)
        }
        Node::Apply(Func::Builtin(BuiltinFn::LeanVerify), args)
            if args.len() == 1 || args.len() == 2 =>
        {
            let name = if args.len() == 2 {
                extract_name(arena, syms, args[1])
            } else {
                "mathrix_claim".to_owned()
            };
            let src = match arena.get(args[0]) {
                Node::Str(s) => emit_lean4_from_claim(&name, s)?,
                _ => emit_lean4_theorem(&name, arena, syms, args[0], None),
            };
            let report = verify_lean4_source(&src);
            let status_str = match &report.verdict {
                LeanVerdict::Verified => "verified".to_owned(),
                LeanVerdict::Refuted { diagnostics } => {
                    let msg = diagnostics
                        .first()
                        .map_or("Lean rejected proof", |d| d.message.as_str());
                    format!("refuted: {msg}")
                }
                LeanVerdict::BackendUnavailable { reason } => {
                    format!("backend_unavailable: {reason}")
                }
            };
            let st_node = arena.str_lit(status_str)?;
            let src_node = arena.str_lit(report.lean_source.trim_end())?;
            Ok(arena.apply_builtin(BuiltinFn::List, vec![st_node, src_node])?)
        }
        Node::Apply(f, args) => {
            let mut out = Vec::with_capacity(args.len());
            for &a in &args {
                out.push(eval_lean_calls(arena, syms, a, cancel)?);
            }
            Ok(arena.intern(Node::Apply(f, out.into_boxed_slice()))?)
        }
    }
}

fn extract_name(arena: &Arena, syms: &SymbolTable, id: ExprId) -> String {
    match arena.get(id) {
        Node::Str(s) => s.to_string(),
        Node::Symbol(s) => syms.name(*s).to_owned(),
        _ => "mathrix_claim".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_valid_lean4_theorems_for_algebra_and_logic() {
        let alg = emit_lean4_from_claim("sq_diff", "x^2 - 1 = (x - 1)*(x + 1)").unwrap();
        assert!(alg.contains("theorem sq_diff (x : Int)"));
        assert!(alg.contains(":= by"));
        // Nonlinear polynomial identity MUST use `ring`, NOT `omega`!
        assert!(alg.contains("ring"), "expected ring tactic, got: {alg}");

        let prop = emit_lean4_from_claim("imp_equiv", "(p -> q) <-> (!p | q)").unwrap();
        assert!(prop.contains("theorem imp_equiv (p q : Prop)"));
        assert!(prop.contains("→"));
        assert!(prop.contains("↔"));
        assert!(prop.contains("tauto"));

        // Rational (`0.5` and `1/2`) inside Real theorem MUST cast as `Real`, NOT `Rat`!
        let real_dec = emit_lean4_from_claim("half_dec", "x + 0.5 = 0.5 + x").unwrap();
        assert!(real_dec.contains("(x : Real)"));
        assert!(
            real_dec.contains(": Real)"),
            "expected Real rational cast, got: {real_dec}"
        );
        assert!(
            !real_dec.contains(": Rat)"),
            "must not mix Rat in Real theorem: {real_dec}"
        );

        let real_frac = emit_lean4_from_claim("half_add", "x + 1/2 = 1/2 + x").unwrap();
        assert!(real_frac.contains("(x : Real)"));
        assert!(
            !real_frac.contains(": Rat)"),
            "must not mix Rat in Real theorem: {real_frac}"
        );

        // Postfix factorial `3! = 6` MUST NOT be mistaken for propositional NOT!
        let fact_thm = emit_lean4_from_claim("fact3", "3! = 6").unwrap();
        assert!(fact_thm.contains("decide") && !fact_thm.contains("tauto"));
    }

    #[test]
    fn adversarial_lean4_blocks_injection_rce_and_unsound_keywords() {
        for malicious in [
            "theorem x : True := by trivial\n#eval IO.println \"pwn\"",
            "1 = 1\n#eval IO.Process.spawn { cmd := \"calc\" }",
            "1 = 2 := by sorry",
            "axiom boom : False",
            "x + 1 = 2; #check Nat",
            "p -> q\naxiom bad : False",
            "unsafe def x := 1",
            "import Std",
        ] {
            let res = emit_lean4_from_claim("claim", malicious);
            assert!(
                matches!(res, Err(LeanError::InvalidClaim(_))),
                "malicious Lean claim `{malicious}` MUST be rejected, got: {res:?}"
            );
        }

        // Direct `verify_lean4_source` MUST ALSO block `#eval` / `sorry` / `axiom` / `IO`!
        let rep = verify_lean4_source("#eval IO.println \"pwn\"");
        assert!(matches!(rep.verdict, LeanVerdict::Refuted { .. }));
    }

    #[test]
    fn missing_lean_binary_reports_honest_backend_unavailable() {
        let rep = verify_lean4_with_command(
            "definitely_missing_mathrix_lean4_binary_xyz",
            &["--server"],
            &[],
            "theorem t : 1 + 1 = 2 := by decide\n",
        );
        assert!(matches!(rep, Err(LeanError::Unavailable(_))));
    }
}
