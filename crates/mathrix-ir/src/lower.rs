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
/// - Explicit `°` (`SNodeKind::Degree`) lowers to `x * (π / 180)` outside Degree-mode trig
///   arguments, and acts as an identity annotation inside Degree-mode forward trig arguments so
///   ONE single outer `π / 180` scales nested mixed expressions like `sin(2*(30° + 15))` and
///   `sin((30° + 60)/2)` consistently without double-scaling `30°` or leaving bare terms unscaled.
/// - `sqrt(x)` lowers to `Pow(x, 1/2)`; `nthroot(n, x)` / `Sqrt { index: Some(n), radicand }`
///   lowers to `Pow(x, Pow(n, -1))`.
pub fn lower(
    ast: &SurfaceAst,
    arena: &mut Arena,
    syms: &mut SymbolTable,
    ctx: &EvalContext,
) -> Result<ExprId, LowerError> {
    lower_node(ast, ast.root, arena, syms, *ctx, false, 0)
}

fn lower_node(
    ast: &SurfaceAst,
    id: SId,
    arena: &mut Arena,
    syms: &mut SymbolTable,
    ctx: EvalContext,
    in_degree_trig_arg: bool,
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
        SNodeKind::Paren(inner) | SNodeKind::Pos(inner) => lower_node(
            ast,
            *inner,
            arena,
            syms,
            ctx,
            in_degree_trig_arg,
            next_depth,
        ),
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
                    let x = lower_node(
                        ast,
                        *inner,
                        arena,
                        syms,
                        ctx,
                        in_degree_trig_arg,
                        next_depth,
                    )?;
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
                                    let lowered = lower_node(
                                        ast,
                                        cur,
                                        arena,
                                        syms,
                                        ctx,
                                        in_degree_trig_arg,
                                        next_depth,
                                    )?;
                                    arena.neg(lowered)?
                                }
                            };
                            terms.push(term);
                        } else {
                            terms.push(lower_node(
                                ast,
                                cur,
                                arena,
                                syms,
                                ctx,
                                in_degree_trig_arg,
                                next_depth,
                            )?);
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
                        factors.push(lower_node(
                            ast,
                            cur,
                            arena,
                            syms,
                            ctx,
                            in_degree_trig_arg,
                            next_depth,
                        )?);
                    }
                }
            }
            Ok(arena.mul(factors)?)
        }
        SNodeKind::Div(a, b) => {
            let la = lower_node(ast, *a, arena, syms, ctx, in_degree_trig_arg, next_depth)?;
            let lb = lower_node(ast, *b, arena, syms, ctx, in_degree_trig_arg, next_depth)?;
            Ok(arena.div(la, lb)?)
        }
        SNodeKind::Pow(a, b) => {
            let la = lower_node(ast, *a, arena, syms, ctx, in_degree_trig_arg, next_depth)?;
            let lb = lower_node(ast, *b, arena, syms, ctx, in_degree_trig_arg, next_depth)?;
            Ok(arena.pow(la, lb)?)
        }
        SNodeKind::Factorial(inner) => {
            let x = lower_node(
                ast,
                *inner,
                arena,
                syms,
                ctx,
                in_degree_trig_arg,
                next_depth,
            )?;
            Ok(arena.apply_builtin(BuiltinFn::Factorial, vec![x])?)
        }
        SNodeKind::Degree(inner) => {
            let x = lower_node(
                ast,
                *inner,
                arena,
                syms,
                ctx,
                in_degree_trig_arg,
                next_depth,
            )?;
            if in_degree_trig_arg {
                // Outer Degree-mode forward trig call applies ONE single `π / 180` conversion.
                Ok(x)
            } else {
                scale_by_deg_to_rad(arena, x)
            }
        }
        SNodeKind::Sqrt { index, radicand } => {
            let rad = lower_node(ast, *radicand, arena, syms, ctx, false, next_depth)?;
            if let Some(idx_id) = index {
                let idx = lower_node(ast, *idx_id, arena, syms, ctx, false, next_depth)?;
                let neg_one = arena.int(-1i64)?;
                let inv_idx = arena.pow(idx, neg_one)?;
                Ok(arena.pow(rad, inv_idx)?)
            } else {
                Ok(arena.sqrt(rad)?)
            }
        }
        SNodeKind::Call { name, args } => lower_call(ast, name, args, arena, syms, ctx, next_depth),
        SNodeKind::Rel { op, lhs, rhs } => {
            let l = lower_node(ast, *lhs, arena, syms, ctx, false, next_depth)?;
            let r = lower_node(ast, *rhs, arena, syms, ctx, false, next_depth)?;
            Ok(arena.rel(*op, l, r)?)
        }
        SNodeKind::StrLit(s) => Ok(arena.str_lit(s.as_str())?),
        SNodeKind::Matrix { rows } => {
            if rows.is_empty() || rows[0].is_empty() {
                return Err(LowerError::InvalidCall {
                    name: "matrix".to_owned(),
                    reason: "matrix or vector cannot be empty",
                });
            }
            let ncols = rows[0].len();
            if rows.iter().any(|r| r.len() != ncols) {
                return Err(LowerError::InvalidCall {
                    name: "matrix".to_owned(),
                    reason: "all matrix rows must have equal length",
                });
            }
            let Ok(r_u16) = u16::try_from(rows.len()) else {
                return Err(LowerError::InvalidCall {
                    name: "matrix".to_owned(),
                    reason: "matrix row count exceeds maximum",
                });
            };
            let Ok(c_u16) = u16::try_from(ncols) else {
                return Err(LowerError::InvalidCall {
                    name: "matrix".to_owned(),
                    reason: "matrix column count exceeds maximum",
                });
            };
            let mut entries = Vec::with_capacity(rows.len() * ncols);
            for row in rows {
                for &cell in row {
                    entries.push(lower_node(ast, cell, arena, syms, ctx, false, next_depth)?);
                }
            }
            Ok(arena.matrix(r_u16, c_u16, entries)?)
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
        let rad = lower_node(ast, args[0], arena, syms, ctx, false, depth)?;
        return Ok(arena.sqrt(rad)?);
    }
    if lower_name == "cbrt" {
        if args.len() != 1 {
            return Err(LowerError::InvalidCall {
                name: name.to_owned(),
                reason: "cbrt expects exactly 1 argument",
            });
        }
        let rad = lower_node(ast, args[0], arena, syms, ctx, false, depth)?;
        let third = arena.rat(Rational::from_i64_pair(1, 3).expect("1/3 is valid"))?;
        return Ok(arena.pow(rad, third)?);
    }
    if lower_name == "sec" || lower_name == "csc" {
        if args.len() != 1 {
            return Err(LowerError::InvalidCall {
                name: name.to_owned(),
                reason: "sec/csc expects exactly 1 argument",
            });
        }
        let arg = if ctx.angle == AngleMode::Degree {
            lower_degree_trig_arg(ast, args[0], arena, syms, ctx, depth)?
        } else {
            lower_node(ast, args[0], arena, syms, ctx, false, depth)?
        };
        let recip_fn = if lower_name == "sec" {
            BuiltinFn::Cos
        } else {
            BuiltinFn::Sin
        };
        let denom = arena.apply_builtin(recip_fn, vec![arg])?;
        let neg_one = arena.int(-1i64)?;
        return Ok(arena.pow(denom, neg_one)?);
    }
    if lower_name == "root" || lower_name == "nthroot" {
        if args.len() != 2 {
            return Err(LowerError::InvalidCall {
                name: name.to_owned(),
                reason: "nthroot expects (n, x)",
            });
        }
        let n = lower_node(ast, args[0], arena, syms, ctx, false, depth)?;
        let x = lower_node(ast, args[1], arena, syms, ctx, false, depth)?;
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
                lower_node(ast, arg_id, arena, syms, ctx, false, depth)?
            };
            lowered_args.push(val);
        }
        return Ok(arena.apply_builtin(builtin, lowered_args)?);
    }

    let mut lowered_args = Vec::with_capacity(args.len());
    for &arg_id in args {
        lowered_args.push(lower_node(ast, arg_id, arena, syms, ctx, false, depth)?);
    }
    let fn_sym = syms.intern(name);
    Ok(arena.apply_user(fn_sym, lowered_args)?)
}

/// Lowers a forward trig argument in [`AngleMode::Degree`].
///
/// Inside `in_degree_trig_arg = true`, explicit `°` acts as an identity annotation while ONE
/// outer `π / 180` scales the whole argument (so nested mixed expressions like
/// `sin(2*(30° + 15))` and `sin((30° + 60)/2)` scale every bare number cleanly!).
/// When a top-level additive chain is ALL explicit `°` (e.g. `sin(30° + 60°)`), distributing
/// `π / 180` across the top-level terms also produces exact syntactic parity with Radian mode.
fn lower_degree_trig_arg(
    ast: &SurfaceAst,
    id: SId,
    arena: &mut Arena,
    syms: &mut SymbolTable,
    ctx: EvalContext,
    depth: u32,
) -> Result<ExprId, LowerError> {
    let unwrapped = unwrap_parens(ast, id);
    if matches!(
        ast.get(unwrapped).kind,
        SNodeKind::Add(_, _) | SNodeKind::Sub(_, _)
    ) {
        let mut work: Vec<(SId, bool)> = vec![(unwrapped, false)];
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
                    let raw = lower_node(ast, cur, arena, syms, ctx, true, depth + 1)?;
                    let scaled = scale_by_deg_to_rad(arena, raw)?;
                    if negated {
                        terms.push(arena.neg(scaled)?);
                    } else {
                        terms.push(scaled);
                    }
                }
            }
        }
        return Ok(arena.add(terms)?);
    }
    let raw = lower_node(ast, id, arena, syms, ctx, true, depth)?;
    scale_by_deg_to_rad(arena, raw)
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
