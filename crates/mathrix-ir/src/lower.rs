use mathrix_num::{Integer, NumError, Rational};
use thiserror::Error;

use crate::arena::{Arena, BuiltinFn, Constant, ExprId};
use crate::exec::{AngleMode, EvalContext, Interrupted};
use crate::surface::{SId, SNodeKind, SurfaceAst};
use crate::symbol::SymbolTable;

/// Errors produced while lowering [`SurfaceAst`] into canonical `CoreIR`.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum LowerError {
    /// The surface AST contains a syntax recovery error node.
    #[error("syntax error near `{0}`")]
    SyntaxError(String),
    /// A numeric literal failed exact conversion.
    #[error("numeric literal error: {0}")]
    Numeric(#[from] NumError),
    /// Resource budget or cancellation interrupted lowering.
    #[error("{0}")]
    Interrupted(#[from] Interrupted),
    /// Unsupported arity or invalid special form.
    #[error("invalid call `{name}`: {reason}")]
    InvalidCall {
        /// Function name.
        name: String,
        /// Human-readable reason.
        reason: &'static str,
    },
}

/// Maximum non-chain recursion depth permitted during `SurfaceAst → CoreIR` lowering.
/// Long left-associative `+`/`-`/`*` chains are flattened iteratively so expressions like
/// `1 + 1 + ... + 1` (thousands of terms) never overflow the call stack.
const MAX_LOWER_DEPTH: u32 = 256;

/// Lowers a parsed [`SurfaceAst`] into canonical `CoreIR` inside `arena`.
///
/// Key invariants (ADR-0003, ADR-0008, Contract v1.1):
/// - `DecimalLit` lowers to an **exact** [`Rational`].
/// - Explicit `°` (`SNodeKind::Degree`) lowers to `x * (π / 180)`.
/// - When [`EvalContext::angle`] is [`AngleMode::Degree`], forward trig arguments (`sin`, `cos`,
///   `tan`) are scaled by `π / 180` **unless** the argument already contains an explicit
///   `SNodeKind::Degree` (preventing double-scaling on `sin(30°)`).
/// - `sqrt(x)` lowers to `Pow(x, 1/2)`; `nthroot(n, x)` / `Sqrt { index: Some(n), radicand }`
///   lowers to `Pow(x, Pow(n, -1))`.
pub fn lower(
    ast: &SurfaceAst,
    arena: &mut Arena,
    syms: &mut SymbolTable,
    ctx: &EvalContext,
) -> Result<ExprId, LowerError> {
    lower_node(ast, ast.root, arena, syms, *ctx, 0)
}

fn lower_node(
    ast: &SurfaceAst,
    id: SId,
    arena: &mut Arena,
    syms: &mut SymbolTable,
    ctx: EvalContext,
    depth: u32,
) -> Result<ExprId, LowerError> {
    if depth >= MAX_LOWER_DEPTH {
        return Err(LowerError::Interrupted(Interrupted::BudgetExceeded));
    }
    let next_depth = depth + 1;
    match &ast.get(id).kind {
        SNodeKind::IntLit(s) => {
            let val = Integer::parse_decimal(s)?;
            Ok(arena.int(val)?)
        }
        SNodeKind::DecimalLit(s) => {
            let r = Rational::from_decimal_str(s)?;
            Ok(arena.rat(r)?)
        }
        SNodeKind::Ident(name) => {
            let sym = syms.intern(name);
            Ok(arena.sym(sym)?)
        }
        SNodeKind::Const(c) => Ok(arena.constant(*c)?),
        SNodeKind::Paren(inner) | SNodeKind::Pos(inner) => {
            lower_node(ast, *inner, arena, syms, ctx, next_depth)
        }
        SNodeKind::Neg(inner) => {
            // Preserve exact negative literals directly when negating an integer/decimal literal
            // (including parenthesized literals like `-(0)` or `-(3.5)`) without extra `Mul(-1, n)`.
            let unwrapped = unwrap_parens(ast, *inner);
            match &ast.get(unwrapped).kind {
                SNodeKind::IntLit(s) => {
                    let val = -Integer::parse_decimal(s)?;
                    Ok(arena.int(val)?)
                }
                SNodeKind::DecimalLit(s) => {
                    let r = -Rational::from_decimal_str(s)?;
                    Ok(arena.rat(r)?)
                }
                _ => {
                    let x = lower_node(ast, *inner, arena, syms, ctx, next_depth)?;
                    Ok(arena.neg(x)?)
                }
            }
        }
        SNodeKind::Add(_, _) | SNodeKind::Sub(_, _) => {
            // Iteratively flatten arbitrary-length left/right additive chains without recursing.
            let mut work: Vec<(SId, bool)> = vec![(id, false)];
            let mut terms: Vec<ExprId> = Vec::new();
            while let Some((cur, negated)) = work.pop() {
                match &ast.get(cur).kind {
                    SNodeKind::Add(a, b) => {
                        work.push((*b, negated));
                        work.push((*a, negated));
                    }
                    SNodeKind::Sub(a, b) => {
                        work.push((*b, !negated));
                        work.push((*a, negated));
                    }
                    _ => {
                        if negated {
                            let unwrapped = unwrap_parens(ast, cur);
                            let term = match &ast.get(unwrapped).kind {
                                SNodeKind::IntLit(s) => arena.int(-Integer::parse_decimal(s)?)?,
                                SNodeKind::DecimalLit(s) => {
                                    arena.rat(-Rational::from_decimal_str(s)?)?
                                }
                                _ => {
                                    let lowered =
                                        lower_node(ast, cur, arena, syms, ctx, next_depth)?;
                                    arena.neg(lowered)?
                                }
                            };
                            terms.push(term);
                        } else {
                            terms.push(lower_node(ast, cur, arena, syms, ctx, next_depth)?);
                        }
                    }
                }
            }
            Ok(arena.add(terms)?)
        }
        SNodeKind::Mul(_, _) | SNodeKind::ImplicitMul(_, _) => {
            // Iteratively flatten arbitrary-length multiplicative chains without recursing.
            let mut work: Vec<SId> = vec![id];
            let mut factors: Vec<ExprId> = Vec::new();
            while let Some(cur) = work.pop() {
                match &ast.get(cur).kind {
                    SNodeKind::Mul(a, b) | SNodeKind::ImplicitMul(a, b) => {
                        work.push(*b);
                        work.push(*a);
                    }
                    _ => {
                        factors.push(lower_node(ast, cur, arena, syms, ctx, next_depth)?);
                    }
                }
            }
            Ok(arena.mul(factors)?)
        }
        SNodeKind::Div(a, b) => {
            let la = lower_node(ast, *a, arena, syms, ctx, next_depth)?;
            let lb = lower_node(ast, *b, arena, syms, ctx, next_depth)?;
            Ok(arena.div(la, lb)?)
        }
        SNodeKind::Pow(a, b) => {
            let la = lower_node(ast, *a, arena, syms, ctx, next_depth)?;
            let lb = lower_node(ast, *b, arena, syms, ctx, next_depth)?;
            Ok(arena.pow(la, lb)?)
        }
        SNodeKind::Factorial(inner) => {
            let x = lower_node(ast, *inner, arena, syms, ctx, next_depth)?;
            Ok(arena.apply_builtin(BuiltinFn::Factorial, vec![x])?)
        }
        SNodeKind::Degree(inner) => {
            let x = lower_node(ast, *inner, arena, syms, ctx, next_depth)?;
            scale_by_deg_to_rad(arena, x)
        }
        SNodeKind::Sqrt { index, radicand } => {
            let rad = lower_node(ast, *radicand, arena, syms, ctx, next_depth)?;
            if let Some(idx_id) = index {
                let idx = lower_node(ast, *idx_id, arena, syms, ctx, next_depth)?;
                let neg_one = arena.int(-1i64)?;
                let inv_idx = arena.pow(idx, neg_one)?;
                Ok(arena.pow(rad, inv_idx)?)
            } else {
                Ok(arena.sqrt(rad)?)
            }
        }
        SNodeKind::Call { name, args } => lower_call(ast, name, args, arena, syms, ctx, next_depth),
        SNodeKind::Rel { op, lhs, rhs } => {
            let l = lower_node(ast, *lhs, arena, syms, ctx, next_depth)?;
            let r = lower_node(ast, *rhs, arena, syms, ctx, next_depth)?;
            Ok(arena.rel(*op, l, r)?)
        }
        SNodeKind::Error(raw) => Err(LowerError::SyntaxError(raw.clone())),
    }
}

fn lower_call(
    ast: &SurfaceAst,
    name: &str,
    args: &[SId],
    arena: &mut Arena,
    syms: &mut SymbolTable,
    ctx: EvalContext,
    depth: u32,
) -> Result<ExprId, LowerError> {
    let lower_name = name.to_ascii_lowercase();
    if lower_name == "sqrt" {
        if args.len() != 1 {
            return Err(LowerError::InvalidCall {
                name: name.to_owned(),
                reason: "sqrt expects exactly 1 argument",
            });
        }
        let rad = lower_node(ast, args[0], arena, syms, ctx, depth)?;
        return Ok(arena.sqrt(rad)?);
    }
    if lower_name == "cbrt" {
        if args.len() != 1 {
            return Err(LowerError::InvalidCall {
                name: name.to_owned(),
                reason: "cbrt expects exactly 1 argument",
            });
        }
        let rad = lower_node(ast, args[0], arena, syms, ctx, depth)?;
        let third = arena.rat(Rational::from_i64_pair(1, 3).expect("1/3 is valid"))?;
        return Ok(arena.pow(rad, third)?);
    }
    if lower_name == "root" || lower_name == "nthroot" {
        if args.len() != 2 {
            return Err(LowerError::InvalidCall {
                name: name.to_owned(),
                reason: "nthroot expects (n, x)",
            });
        }
        let n = lower_node(ast, args[0], arena, syms, ctx, depth)?;
        let x = lower_node(ast, args[1], arena, syms, ctx, depth)?;
        let neg_one = arena.int(-1i64)?;
        let inv_n = arena.pow(n, neg_one)?;
        return Ok(arena.pow(x, inv_n)?);
    }

    if let Some(builtin) = BuiltinFn::from_name_and_arity(&lower_name, args.len()) {
        let mut lowered_args = Vec::with_capacity(args.len());
        for (i, &arg_id) in args.iter().enumerate() {
            let val = if i == 0 && builtin.is_forward_trig() && ctx.angle == AngleMode::Degree {
                lower_degree_trig_arg(ast, arg_id, arena, syms, ctx, depth)?
            } else {
                lower_node(ast, arg_id, arena, syms, ctx, depth)?
            };
            lowered_args.push(val);
        }
        return Ok(arena.apply_builtin(builtin, lowered_args)?);
    }

    let mut lowered_args = Vec::with_capacity(args.len());
    for &arg_id in args {
        lowered_args.push(lower_node(ast, arg_id, arena, syms, ctx, depth)?);
    }
    let fn_sym = syms.intern(name);
    Ok(arena.apply_user(fn_sym, lowered_args)?)
}

/// Lowers the argument of a forward trig function when [`AngleMode::Degree`] is active.
///
/// Distributes the `π/180` conversion factor term-by-term across top-level additive chains so
/// mixed expressions like `sin(30° + 60)` or `sin(x + 90°)` scale only the terms that do NOT
/// already carry an explicit `°` suffix (never double-scaling `30°` or leaving `60` unscaled).
fn lower_degree_trig_arg(
    ast: &SurfaceAst,
    id: SId,
    arena: &mut Arena,
    syms: &mut SymbolTable,
    ctx: EvalContext,
    depth: u32,
) -> Result<ExprId, LowerError> {
    if depth >= MAX_LOWER_DEPTH {
        return Err(LowerError::Interrupted(Interrupted::BudgetExceeded));
    }
    let next_depth = depth + 1;
    match &ast.get(id).kind {
        SNodeKind::Paren(inner) | SNodeKind::Pos(inner) => {
            lower_degree_trig_arg(ast, *inner, arena, syms, ctx, next_depth)
        }
        SNodeKind::Neg(inner) => {
            let inner_val = lower_degree_trig_arg(ast, *inner, arena, syms, ctx, next_depth)?;
            Ok(arena.neg(inner_val)?)
        }
        SNodeKind::Add(_, _) | SNodeKind::Sub(_, _) => {
            let mut work: Vec<(SId, bool)> = vec![(id, false)];
            let mut terms: Vec<ExprId> = Vec::new();
            while let Some((cur, negated)) = work.pop() {
                match &ast.get(cur).kind {
                    SNodeKind::Add(a, b) => {
                        work.push((*b, negated));
                        work.push((*a, negated));
                    }
                    SNodeKind::Sub(a, b) => {
                        work.push((*b, !negated));
                        work.push((*a, negated));
                    }
                    SNodeKind::Paren(inner) | SNodeKind::Pos(inner) => {
                        work.push((*inner, negated));
                    }
                    _ => {
                        let mut lowered = lower_node(ast, cur, arena, syms, ctx, next_depth)?;
                        if !contains_explicit_degree(ast, cur) {
                            lowered = scale_by_deg_to_rad(arena, lowered)?;
                        }
                        if negated {
                            terms.push(arena.neg(lowered)?);
                        } else {
                            terms.push(lowered);
                        }
                    }
                }
            }
            Ok(arena.add(terms)?)
        }
        _ => {
            let mut val = lower_node(ast, id, arena, syms, ctx, next_depth)?;
            if !contains_explicit_degree(ast, id) {
                val = scale_by_deg_to_rad(arena, val)?;
            }
            Ok(val)
        }
    }
}

fn unwrap_parens(ast: &SurfaceAst, mut id: SId) -> SId {
    while let SNodeKind::Paren(inner) | SNodeKind::Pos(inner) = &ast.get(id).kind {
        id = *inner;
    }
    id
}

fn scale_by_deg_to_rad(arena: &mut Arena, expr: ExprId) -> Result<ExprId, LowerError> {
    let factor = arena.rat(Rational::from_i64_pair(1, 180).expect("1/180 is valid"))?;
    let pi = arena.constant(Constant::Pi)?;
    Ok(arena.mul(vec![expr, factor, pi])?)
}

/// Checks iteratively whether a surface subtree contains an explicit `°` suffix (Contract v1.1).
/// Prevents double-multiplying by `π/180` when `AngleMode::Degree` is active and the user writes
/// `sin(30°)` or `sin(30° + 60°)`.
fn contains_explicit_degree(ast: &SurfaceAst, root: SId) -> bool {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        match &ast.get(id).kind {
            SNodeKind::Degree(_) => return true,
            SNodeKind::Paren(a)
            | SNodeKind::Neg(a)
            | SNodeKind::Pos(a)
            | SNodeKind::Factorial(a) => stack.push(*a),
            SNodeKind::Add(a, b)
            | SNodeKind::Sub(a, b)
            | SNodeKind::Mul(a, b)
            | SNodeKind::ImplicitMul(a, b)
            | SNodeKind::Div(a, b)
            | SNodeKind::Pow(a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            SNodeKind::Sqrt { index, radicand } => {
                if let Some(i) = index {
                    stack.push(*i);
                }
                stack.push(*radicand);
            }
            SNodeKind::IntLit(_)
            | SNodeKind::DecimalLit(_)
            | SNodeKind::Ident(_)
            | SNodeKind::Const(_)
            | SNodeKind::Call { .. }
            | SNodeKind::Rel { .. }
            | SNodeKind::Error(_) => {}
        }
    }
    false
}
