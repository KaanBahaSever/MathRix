//! Stack-based bytecode compiler and evaluator (`f64` scalar, batched 1D, and [`Interval64`]).

use std::f64::consts::{E, PI};

use mathrix_ir::{Arena, BuiltinFn, Constant, ExprId, Func, Node, SymbolId, SymbolTable};
use mathrix_num::{Ball, Precision, Rational};
use thiserror::Error;

use crate::interval::{Interval64, IntervalEval, pow_odd_rat_f64};

/// Euler–Mascheroni constant `γ` in `f64`.
const EULER_GAMMA: f64 = 0.577_215_664_901_532_9;

/// Maximum bytecode instruction count accepted by [`Program::compile`] to guard against
/// exponential DAG blowup during tree expansion.
pub const MAX_PROGRAM_OPS: usize = 16_384;

/// Maximum expression depth allowed during bytecode compilation.
const MAX_COMPILE_DEPTH: u32 = 256;

/// Error returned when a `CoreIR` expression cannot be compiled to fast visual bytecode.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CompileError {
    /// Expression contains an undefined, infinite, or imaginary constant.
    #[error("unsupported constant `{0}` in real f64 evaluator")]
    UnsupportedConstant(&'static str),
    /// Expression references a symbol not listed in `params`.
    #[error("unbound variable `{0}`")]
    UnboundSymbol(String),
    /// Expression calls an unsupported built-in or user-defined function.
    #[error("unsupported function `{0}` in fast evaluator")]
    UnsupportedFunction(String),
    /// Relational expression (`=`, `<`, ...) cannot be evaluated as a scalar function.
    #[error("relational expression cannot be compiled directly as a scalar curve")]
    RelationalExpression,
    /// Expression exceeded bytecode instruction or depth budget.
    #[error("expression exceeds bytecode compiler complexity limit")]
    ComplexityLimit,
}

/// Compact stack-machine instruction.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Op {
    /// Push a constant `f64`.
    PushConst(f64),
    /// Push parameter `params[idx]`.
    LoadParam(u16),
    /// Pop `b, a` → push `a + b`.
    Add,
    /// Pop `b, a` → push `a - b`.
    Sub,
    /// Pop `b, a` → push `a * b`.
    Mul,
    /// Pop `b, a` → push `a / b`.
    Div,
    /// Pop `a` → push `-a`.
    Neg,
    /// Pop `a` → push `a^n` for exact integer `n`.
    PowInt(i32),
    /// Pop `a` → push `a^(p/q)` for reduced rational `p/q` with odd `q >= 3`.
    PowOddRat(i32, i32),
    /// Pop `b, a` → push `a^b` (general real power: `a > 0`, or `a == 0 && b > 0`).
    Pow,
    /// Pop `a` → push `√a`.
    Sqrt,
    /// Pop `a` → push `∛a`.
    Cbrt,
    /// Pop `a` → push `|a|`.
    Abs,
    /// Pop `a` → push `sin(a)` (radians).
    Sin,
    /// Pop `a` → push `cos(a)` (radians).
    Cos,
    /// Pop `a` → push `tan(a)` (radians).
    Tan,
    /// Pop `a` → push `exp(a)`.
    Exp,
    /// Pop `a` → push `ln(a)`.
    Ln,
    /// Pop `a` → push `log10(a)`.
    Log10,
}

/// Compiled bytecode program ready for 120 FPS scalar, batched, or interval evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    ops: Vec<Op>,
    param_count: usize,
    max_stack: usize,
}

impl Program {
    /// Compiles `root` from `arena` into stack bytecode parameterized by `params`.
    pub fn compile(
        arena: &Arena,
        syms: &SymbolTable,
        root: ExprId,
        params: &[SymbolId],
    ) -> Result<Self, CompileError> {
        let mut ops = Vec::with_capacity(32);
        compile_node(arena, syms, root, params, &mut ops, 0)?;
        let max_stack = compute_max_stack(&ops);
        Ok(Self {
            ops,
            param_count: params.len(),
            max_stack,
        })
    }

    /// Returns the compiled instruction slice (for inspection/tests).
    #[inline]
    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    /// Number of input parameters expected by [`Self::eval_f64`] / [`Self::eval_interval`].
    #[inline]
    pub fn param_count(&self) -> usize {
        self.param_count
    }

    /// Evaluates the program at scalar `f64` parameter values.
    #[inline]
    pub fn eval_f64(&self, args: &[f64]) -> f64 {
        if self.max_stack <= 64 {
            let mut stack = [0.0_f64; 64];
            let mut sp = 0usize;
            for &op in &self.ops {
                exec_f64_op(op, args, &mut stack, &mut sp);
            }
            if sp > 0 { stack[sp - 1] } else { f64::NAN }
        } else {
            let mut stack = vec![0.0_f64; self.max_stack];
            let mut sp = 0usize;
            for &op in &self.ops {
                exec_f64_op(op, args, &mut stack, &mut sp);
            }
            if sp > 0 { stack[sp - 1] } else { f64::NAN }
        }
    }

    /// Evaluates a 1-parameter program across `xs` into `out` with zero heap allocations per point.
    pub fn eval_batch_1d(&self, xs: &[f64], out: &mut [f64]) {
        let n = xs.len().min(out.len());
        if self.max_stack <= 64 {
            let mut stack = [0.0_f64; 64];
            for i in 0..n {
                let arg = [xs[i]];
                let mut sp = 0usize;
                for &op in &self.ops {
                    exec_f64_op(op, &arg, &mut stack, &mut sp);
                }
                out[i] = if sp > 0 { stack[sp - 1] } else { f64::NAN };
            }
        } else {
            let mut stack = vec![0.0_f64; self.max_stack];
            for i in 0..n {
                let arg = [xs[i]];
                let mut sp = 0usize;
                for &op in &self.ops {
                    exec_f64_op(op, &arg, &mut stack, &mut sp);
                }
                out[i] = if sp > 0 { stack[sp - 1] } else { f64::NAN };
            }
        }
    }

    /// Evaluates the program conservatively over [`Interval64`] inputs, tracking pole and
    /// partial-domain flags.
    pub fn eval_interval(&self, args: &[Interval64]) -> IntervalEval {
        let mut stack = Vec::with_capacity(self.max_stack.max(8));
        let mut pole = false;
        let mut partial_domain = false;

        for &op in &self.ops {
            match op {
                Op::PushConst(c) => stack.push(Interval64::point(c)),
                Op::LoadParam(idx) => {
                    let v = args
                        .get(usize::from(idx))
                        .copied()
                        .unwrap_or(Interval64::EMPTY);
                    stack.push(v);
                }
                Op::Add => {
                    let b = stack.pop().unwrap_or(Interval64::EMPTY);
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.add(b));
                }
                Op::Sub => {
                    let b = stack.pop().unwrap_or(Interval64::EMPTY);
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.sub(b));
                }
                Op::Mul => {
                    let b = stack.pop().unwrap_or(Interval64::EMPTY);
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.mul(b));
                }
                Op::Div => {
                    let b = stack.pop().unwrap_or(Interval64::EMPTY);
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    let (res, hit_pole) = a.div_checked(b);
                    pole |= hit_pole;
                    stack.push(res);
                }
                Op::Neg => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.neg());
                }
                Op::PowInt(n) => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    let (res, hit_pole, part) = a.pow_int_checked(n);
                    pole |= hit_pole;
                    partial_domain |= part;
                    stack.push(res);
                }
                Op::PowOddRat(p, q) => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    let (res, hit_pole, part) = a.pow_odd_rat_checked(p, q);
                    pole |= hit_pole;
                    partial_domain |= part;
                    stack.push(res);
                }
                Op::Pow => {
                    let b = stack.pop().unwrap_or(Interval64::EMPTY);
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    let (res, hit_pole, part) = a.pow_checked(b);
                    pole |= hit_pole;
                    partial_domain |= part;
                    stack.push(res);
                }
                Op::Sqrt => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    let (res, part) = a.sqrt_checked();
                    partial_domain |= part;
                    stack.push(res);
                }
                Op::Cbrt => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.cbrt());
                }
                Op::Abs => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.abs());
                }
                Op::Sin => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.sin());
                }
                Op::Cos => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.cos());
                }
                Op::Tan => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    let (res, hit_pole) = a.tan_checked();
                    pole |= hit_pole;
                    stack.push(res);
                }
                Op::Exp => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    stack.push(a.exp());
                }
                Op::Ln => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    let (res, hit_pole, part) = a.ln_checked();
                    pole |= hit_pole;
                    partial_domain |= part;
                    stack.push(res);
                }
                Op::Log10 => {
                    let a = stack.pop().unwrap_or(Interval64::EMPTY);
                    let (res, hit_pole, part) = a.log10_checked();
                    pole |= hit_pole;
                    partial_domain |= part;
                    stack.push(res);
                }
            }
        }

        let range = stack.pop().unwrap_or(Interval64::EMPTY);
        IntervalEval {
            range,
            pole,
            partial_domain,
        }
    }
}

#[inline]
fn exec_f64_op(op: Op, args: &[f64], stack: &mut [f64], sp: &mut usize) {
    match op {
        Op::PushConst(c) => {
            stack[*sp] = c;
            *sp += 1;
        }
        Op::LoadParam(idx) => {
            stack[*sp] = args.get(usize::from(idx)).copied().unwrap_or(f64::NAN);
            *sp += 1;
        }
        Op::Add => {
            *sp -= 1;
            stack[*sp - 1] += stack[*sp];
        }
        Op::Sub => {
            *sp -= 1;
            stack[*sp - 1] -= stack[*sp];
        }
        Op::Mul => {
            *sp -= 1;
            stack[*sp - 1] *= stack[*sp];
        }
        Op::Div => {
            *sp -= 1;
            let a = stack[*sp - 1];
            let b = stack[*sp];
            // True division by zero is undefined (never propagate IEEE `±inf` into `1/(1/0) = 0`).
            stack[*sp - 1] = if b == 0.0 { f64::NAN } else { a / b };
        }
        Op::Neg => {
            stack[*sp - 1] = -stack[*sp - 1];
        }
        Op::PowInt(n) => {
            let x = stack[*sp - 1];
            // Strictly propagate NaN and reject `0^0` / `0^(neg)`.
            stack[*sp - 1] = if x.is_nan() || (n <= 0 && x == 0.0) {
                f64::NAN
            } else {
                x.powi(n)
            };
        }
        Op::PowOddRat(p, q) => {
            stack[*sp - 1] = pow_odd_rat_f64(stack[*sp - 1], p, q);
        }
        Op::Pow => {
            *sp -= 1;
            let a = stack[*sp - 1];
            let b = stack[*sp];
            // General real power is strictly defined for `a > 0` or (`a == 0 && b > 0`), matching
            // `Interval64::pow_checked` identically so point & interval domains never diverge.
            stack[*sp - 1] = if a.is_nan() || b.is_nan() || a < 0.0 || (a == 0.0 && b <= 0.0) {
                f64::NAN
            } else if a == 0.0 {
                0.0
            } else {
                a.powf(b)
            };
        }
        Op::Sqrt => {
            stack[*sp - 1] = stack[*sp - 1].sqrt();
        }
        Op::Cbrt => {
            stack[*sp - 1] = stack[*sp - 1].cbrt();
        }
        Op::Abs => {
            stack[*sp - 1] = stack[*sp - 1].abs();
        }
        Op::Sin => {
            stack[*sp - 1] = stack[*sp - 1].sin();
        }
        Op::Cos => {
            stack[*sp - 1] = stack[*sp - 1].cos();
        }
        Op::Tan => {
            stack[*sp - 1] = stack[*sp - 1].tan();
        }
        Op::Exp => {
            stack[*sp - 1] = stack[*sp - 1].exp();
        }
        Op::Ln => {
            let x = stack[*sp - 1];
            // Real domain of `ln` is strictly `x > 0` (reject IEEE `0.0.ln() == -inf`).
            stack[*sp - 1] = if x <= 0.0 || x.is_nan() {
                f64::NAN
            } else {
                x.ln()
            };
        }
        Op::Log10 => {
            let x = stack[*sp - 1];
            stack[*sp - 1] = if x <= 0.0 || x.is_nan() {
                f64::NAN
            } else {
                x.log10()
            };
        }
    }
}

fn compute_max_stack(ops: &[Op]) -> usize {
    let mut cur = 0usize;
    let mut max_s = 0usize;
    for &op in ops {
        match op {
            Op::PushConst(_) | Op::LoadParam(_) => cur += 1,
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Pow => cur = cur.saturating_sub(1),
            Op::Neg
            | Op::PowInt(_)
            | Op::PowOddRat(_, _)
            | Op::Sqrt
            | Op::Cbrt
            | Op::Abs
            | Op::Sin
            | Op::Cos
            | Op::Tan
            | Op::Exp
            | Op::Ln
            | Op::Log10 => {}
        }
        if cur > max_s {
            max_s = cur;
        }
    }
    max_s.max(1)
}

fn push_op(ops: &mut Vec<Op>, op: Op) -> Result<(), CompileError> {
    if ops.len() >= MAX_PROGRAM_OPS {
        return Err(CompileError::ComplexityLimit);
    }
    ops.push(op);
    Ok(())
}

fn compile_node(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
    params: &[SymbolId],
    ops: &mut Vec<Op>,
    depth: u32,
) -> Result<(), CompileError> {
    if depth >= MAX_COMPILE_DEPTH || ops.len() >= MAX_PROGRAM_OPS {
        return Err(CompileError::ComplexityLimit);
    }
    let next_depth = depth + 1;

    match arena.get(id) {
        Node::Integer(i) => {
            let v = integer_to_f64(i);
            push_op(ops, Op::PushConst(v))
        }
        Node::Rational(r) => {
            let v = rational_to_f64(r);
            push_op(ops, Op::PushConst(v))
        }
        Node::Constant(c) => match c {
            Constant::Pi => push_op(ops, Op::PushConst(PI)),
            Constant::E => push_op(ops, Op::PushConst(E)),
            Constant::EulerGamma => push_op(ops, Op::PushConst(EULER_GAMMA)),
            Constant::I => Err(CompileError::UnsupportedConstant("i")),
            Constant::Infinity => Err(CompileError::UnsupportedConstant("inf")),
            Constant::Undefined => Err(CompileError::UnsupportedConstant("undefined")),
            Constant::True => Err(CompileError::UnsupportedConstant("true")),
            Constant::False => Err(CompileError::UnsupportedConstant("false")),
        },
        Node::Symbol(s) => {
            let Some(idx) = params.iter().position(|p| p == s) else {
                return Err(CompileError::UnboundSymbol(syms.name(*s).to_owned()));
            };
            let idx_u16 = u16::try_from(idx).map_err(|_| CompileError::ComplexityLimit)?;
            push_op(ops, Op::LoadParam(idx_u16))
        }
        Node::Add(terms) => {
            compile_node(arena, syms, terms[0], params, ops, next_depth)?;
            for &t in &terms[1..] {
                compile_node(arena, syms, t, params, ops, next_depth)?;
                push_op(ops, Op::Add)?;
            }
            Ok(())
        }
        Node::Mul(factors) => {
            // Recognize clean division `a * b^(-1)` to emit `Div` directly for tighter intervals.
            let mut num = Vec::new();
            let mut den = Vec::new();
            let mut neg = false;
            for &f in factors {
                match arena.get(f) {
                    Node::Integer(i) if i.is_neg_one() => neg = !neg,
                    Node::Pow(base, exp) if matches!(arena.get(*exp), Node::Integer(k) if k.is_neg_one()) =>
                    {
                        den.push(*base);
                    }
                    _ => num.push(f),
                }
            }
            if num.is_empty() {
                push_op(ops, Op::PushConst(1.0))?;
            } else {
                compile_node(arena, syms, num[0], params, ops, next_depth)?;
                for &f in &num[1..] {
                    compile_node(arena, syms, f, params, ops, next_depth)?;
                    push_op(ops, Op::Mul)?;
                }
            }
            if !den.is_empty() {
                compile_node(arena, syms, den[0], params, ops, next_depth)?;
                for &d in &den[1..] {
                    compile_node(arena, syms, d, params, ops, next_depth)?;
                    push_op(ops, Op::Mul)?;
                }
                push_op(ops, Op::Div)?;
            }
            if neg {
                push_op(ops, Op::Neg)?;
            }
            Ok(())
        }
        Node::Pow(base, exp) => {
            // Fast specialized paths: integer power, sqrt (1/2), cbrt (1/3), and odd-denominator
            // rational powers (`x^(2/3)`, `nthroot(5, x)`), working on both simplified `Rational`
            // nodes and raw lowered `p * q^(-1)` / `q^(-1)` trees.
            if let Node::Integer(k) = arena.get(*exp)
                && let Some(ki) = k.to_i64().and_then(|v| i32::try_from(v).ok())
            {
                compile_node(arena, syms, *base, params, ops, next_depth)?;
                return push_op(ops, Op::PowInt(ki));
            }
            if let Some((p, q)) = extract_small_rational(arena, *exp) {
                if q == 1 {
                    compile_node(arena, syms, *base, params, ops, next_depth)?;
                    return push_op(ops, Op::PowInt(p));
                }
                if p == 1 && q == 2 {
                    compile_node(arena, syms, *base, params, ops, next_depth)?;
                    return push_op(ops, Op::Sqrt);
                }
                if p == 1 && q == 3 {
                    compile_node(arena, syms, *base, params, ops, next_depth)?;
                    return push_op(ops, Op::Cbrt);
                }
                if p == -1 && q == 2 {
                    push_op(ops, Op::PushConst(1.0))?;
                    compile_node(arena, syms, *base, params, ops, next_depth)?;
                    push_op(ops, Op::Sqrt)?;
                    return push_op(ops, Op::Div);
                }
                if p == -1 && q == 3 {
                    push_op(ops, Op::PushConst(1.0))?;
                    compile_node(arena, syms, *base, params, ops, next_depth)?;
                    push_op(ops, Op::Cbrt)?;
                    return push_op(ops, Op::Div);
                }
                if q >= 3 && q % 2 == 1 {
                    compile_node(arena, syms, *base, params, ops, next_depth)?;
                    return push_op(ops, Op::PowOddRat(p, q));
                }
            }
            compile_node(arena, syms, *base, params, ops, next_depth)?;
            compile_node(arena, syms, *exp, params, ops, next_depth)?;
            push_op(ops, Op::Pow)
        }
        Node::Apply(Func::Builtin(bf), args) => match (bf, args.as_ref()) {
            (BuiltinFn::Abs, [x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)?;
                push_op(ops, Op::Abs)
            }
            (BuiltinFn::Sin, [x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)?;
                push_op(ops, Op::Sin)
            }
            (BuiltinFn::Cos, [x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)?;
                push_op(ops, Op::Cos)
            }
            (BuiltinFn::Tan, [x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)?;
                push_op(ops, Op::Tan)
            }
            (BuiltinFn::Exp, [x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)?;
                push_op(ops, Op::Exp)
            }
            (BuiltinFn::Ln, [x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)?;
                push_op(ops, Op::Ln)
            }
            (BuiltinFn::Log10, [x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)?;
                push_op(ops, Op::Log10)
            }
            (BuiltinFn::LogBase, [b, x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)?;
                push_op(ops, Op::Ln)?;
                compile_node(arena, syms, *b, params, ops, next_depth)?;
                push_op(ops, Op::Ln)?;
                push_op(ops, Op::Div)
            }
            (BuiltinFn::Expand | BuiltinFn::Simplify, [x]) => {
                compile_node(arena, syms, *x, params, ops, next_depth)
            }
            _ => Err(CompileError::UnsupportedFunction(bf.code_name().to_owned())),
        },
        Node::Apply(Func::User(s), _) => {
            Err(CompileError::UnsupportedFunction(syms.name(*s).to_owned()))
        }
        Node::Rel(_, _, _) => Err(CompileError::RelationalExpression),
        Node::Matrix { .. } => Err(CompileError::UnsupportedFunction("matrix".to_owned())),
        Node::Str(_) => Err(CompileError::UnsupportedFunction("string".to_owned())),
    }
}

fn integer_to_f64(i: &mathrix_num::Integer) -> f64 {
    if let Some(v) = i.to_i64() {
        return v as f64;
    }
    Ball::from_integer(i, Precision::clamped(64))
        .to_decimal(17)
        .and_then(|d| d.to_canonical_string().parse::<f64>().ok())
        .unwrap_or(if i.is_negative() {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        })
}

/// Extracts a reduced small rational `(numer, denom)` (`denom >= 1`) from an exponent node,
/// recognizing both simplified `Node::Rational` and raw lowered `p * q^(-1)` / `q^(-1)` trees
/// (such as `2/3`, `-2/3`, or `nthroot(5, x)` before simplification).
fn extract_small_rational(arena: &Arena, id: ExprId) -> Option<(i32, i32)> {
    let r = match arena.get(id) {
        Node::Rational(r) => r.clone(),
        Node::Pow(q_node, neg_exp) if matches!(arena.get(*neg_exp), Node::Integer(k) if k.is_neg_one()) =>
        {
            let Node::Integer(q) = arena.get(*q_node) else {
                return None;
            };
            if q.is_zero() {
                return None;
            }
            Rational::from_i64_pair(1, q.to_i64()?).ok()?
        }
        Node::Mul(factors) => {
            let mut acc = Rational::one();
            for &f in factors {
                match arena.get(f) {
                    Node::Integer(k) => acc = acc * Rational::from_integer(k.clone()),
                    Node::Rational(r) => acc = acc * r.clone(),
                    Node::Pow(q_node, neg_exp) if matches!(arena.get(*neg_exp), Node::Integer(k) if k.is_neg_one()) =>
                    {
                        let Node::Integer(q) = arena.get(*q_node) else {
                            return None;
                        };
                        if q.is_zero() {
                            return None;
                        }
                        acc = acc * Rational::from_i64_pair(1, q.to_i64()?).ok()?;
                    }
                    _ => return None,
                }
            }
            acc
        }
        _ => return None,
    };
    let p = r.numer().to_i64().and_then(|v| i32::try_from(v).ok())?;
    let q = r.denom().to_i64().and_then(|v| i32::try_from(v).ok())?;
    (q >= 1).then_some((p, q))
}

fn rational_to_f64(r: &Rational) -> f64 {
    if let (Some(n), Some(d)) = (r.numer().to_i64(), r.denom().to_i64()) {
        return (n as f64) / (d as f64);
    }
    Ball::from_rational(r, Precision::clamped(64))
        .to_decimal(17)
        .and_then(|d| d.to_canonical_string().parse::<f64>().ok())
        .unwrap_or(f64::NAN)
}
