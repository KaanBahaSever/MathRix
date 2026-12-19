#![forbid(unsafe_code)]

//! 100% rule-based symbolic differentiation with pedagogical step traces (ADR-0005, ADR-0008).
//!
//! Key guarantees:
//! - Every recursive step calls [`RewriteCtx::tick`], honoring cooperative cancellation and step
//!   budgets so pathological expressions never hang the worker.
//! - TI-Nspire Degree Mode consistency: because `mathrix-ir::lower` lowers `sin(x)` in
//!   [`mathrix_ir::AngleMode::Degree`] to `sin((π/180)*x)`, the chain rule automatically yields
//!   `(π/180)*cos((π/180)*x)` with transparent step traces. Use
//!   [`used_degree_trig_in_calculus`] to surface the calm `"Switch to radians"` hint chip.
//! - First-class polar tangent slope via [`polar_slope`]:
//!   `dy/dx = (r'(θ)·sin(θ) + r(θ)·cos(θ)) / (r'(θ)·cos(θ) - r(θ)·sin(θ))`.

mod integrate;
mod limit;
mod rubi_table;

pub use integrate::{
    SPRINT7_INTEGRATE_RULE_IDS, eval_integrate_calls, integrate, integrate_definite,
};
pub use limit::{LimitDir, SPRINT6_LIMIT_RULE_IDS, eval_limit_calls, limit};
pub use rubi_table::{RUBI_PHASE2_RULES, RubiCategory, RubiRule};

use mathrix_ir::{
    AngleMode, Arena, BuiltinFn, Constant, ExprId, Func, Interrupted, Node, RelOp, SymbolId,
};
use mathrix_num::{Integer, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, simplify};
use mathrix_steps::{Assume, ExprPath, RuleId, Step, StepKind, StepLevel, Template};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

/// Maximum differentiation order accepted by [`diff_nth`] / `diff(expr, var, n)` to guard against
/// accidental expression blowup.
pub const MAX_DIFF_ORDER: u32 = 16;

/// Canonical Sprint 2 calculus `RuleId`s that must exist in `locales/{en,tr}.toml` under `[steps]`.
pub const SPRINT2_CALC_RULE_IDS: &[RuleId] = &[
    RuleId("calc.diff_const"),
    RuleId("calc.diff_var"),
    RuleId("calc.diff_sum"),
    RuleId("calc.diff_const_mul"),
    RuleId("calc.diff_product"),
    RuleId("calc.diff_quotient"),
    RuleId("calc.diff_power"),
    RuleId("calc.diff_gen_power"),
    RuleId("calc.diff_chain"),
    RuleId("calc.diff_trig"),
    RuleId("calc.diff_exp_ln"),
    RuleId("calc.diff_abs"),
    RuleId("calc.polar_slope"),
];

/// Differentiates `expr` with respect to `var`, emitting pedagogical steps into `rcx.sink`, and
/// post-simplifies the result with [`SimplifyGoal::Auto`].
pub fn diff(rcx: &mut RewriteCtx<'_>, expr: ExprId, var: SymbolId) -> Result<ExprId, Interrupted> {
    let var_expr = rcx.arena.sym(var)?;
    let raw = diff_rec(rcx, expr, var, var_expr)?;
    simplify(rcx, raw, SimplifyGoal::Auto)
}

/// Computes the `order`-th derivative of `expr` with respect to `var` (`0 <= order <= MAX_DIFF_ORDER`).
pub fn diff_nth(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    order: u32,
) -> Result<ExprId, Interrupted> {
    if order > MAX_DIFF_ORDER {
        return Err(Interrupted::BudgetExceeded);
    }
    let mut cur = expr;
    for _ in 0..order {
        rcx.tick()?;
        cur = diff(rcx, cur, var)?;
    }
    Ok(cur)
}

/// Evaluates all [`BuiltinFn::Diff`] calls embedded inside `expr` (bottom-up), returning the
/// resulting expression ready for further simplification or verification.
///
/// Supports both `diff(expr, var)` and `diff(expr, var, order)`.
pub fn eval_diff_calls(rcx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, Interrupted> {
    rcx.tick()?;
    match rcx.arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut changed = false;
            let mut next = Vec::with_capacity(entries.len());
            for &e in &entries {
                let ne = eval_diff_calls(rcx, e)?;
                if ne != e {
                    changed = true;
                }
                next.push(ne);
            }
            if changed {
                rcx.arena.matrix(rows, cols, next)
            } else {
                Ok(expr)
            }
        }
        Node::Add(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = eval_diff_calls(rcx, c)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed {
                rcx.arena.add(next)
            } else {
                Ok(expr)
            }
        }
        Node::Mul(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = eval_diff_calls(rcx, c)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed {
                rcx.arena.mul(next)
            } else {
                Ok(expr)
            }
        }
        Node::Pow(b, e) => {
            let nb = eval_diff_calls(rcx, b)?;
            let ne = eval_diff_calls(rcx, e)?;
            if nb != b || ne != e {
                rcx.arena.pow(nb, ne)
            } else {
                Ok(expr)
            }
        }
        Node::Rel(op, l, r) => {
            let nl = eval_diff_calls(rcx, l)?;
            let nr = eval_diff_calls(rcx, r)?;
            if nl != l || nr != r {
                rcx.arena.rel(op, nl, nr)
            } else {
                Ok(expr)
            }
        }
        Node::Apply(Func::Builtin(BuiltinFn::Diff), args) if args.len() == 2 || args.len() == 3 => {
            let target = eval_diff_calls(rcx, args[0])?;
            let Node::Symbol(var_sym) = rcx.arena.get(args[1]).clone() else {
                return Ok(expr);
            };
            let order = if args.len() == 3 {
                match rcx.arena.get(args[2]) {
                    Node::Integer(k) if k.is_negative() => return Ok(expr),
                    Node::Integer(k) => {
                        let Some(n) = k.to_u32() else {
                            return Err(Interrupted::BudgetExceeded);
                        };
                        n
                    }
                    _ => return Ok(expr),
                }
            } else {
                1
            };
            diff_nth(rcx, target, var_sym, order)
        }
        Node::Apply(f, args) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                let na = eval_diff_calls(rcx, a)?;
                if na != a {
                    changed = true;
                }
                next.push(na);
            }
            if changed {
                rcx.arena.intern(Node::Apply(f, next.into_boxed_slice()))
            } else {
                Ok(expr)
            }
        }
    }
}

/// Computes the exact polar tangent slope `dy/dx` for a polar curve `r = r_of_theta(theta)`.
///
/// - In [`AngleMode::Radian`]: `dy/dx = (r'(θ)·sin(θ) + r(θ)·cos(θ)) / (r'(θ)·cos(θ) - r(θ)·sin(θ))`.
/// - In [`AngleMode::Degree`]: `x(θ) = r(θ)·cos(kθ)`, `y(θ) = r(θ)·sin(kθ)` with `k = π/180`, so
///   `dy/dx = (r'(θ)·sin(kθ) + k·r(θ)·cos(kθ)) / (r'(θ)·cos(kθ) - k·r(θ)·sin(kθ))`.
///
/// Post-simplifies via [`SimplifyGoal::Auto`].
pub fn polar_slope(
    rcx: &mut RewriteCtx<'_>,
    r_of_theta: ExprId,
    theta: SymbolId,
) -> Result<ExprId, Interrupted> {
    rcx.tick()?;
    let theta_expr = rcx.arena.sym(theta)?;
    let r_prime = diff(rcx, r_of_theta, theta)?;

    let (sin_t, cos_t, num_b, den_b) = if rcx.ctx.angle == AngleMode::Degree {
        let deg_rat = rcx
            .arena
            .rat(Rational::from_i64_pair(1, 180).expect("1/180 is valid"))?;
        let pi = rcx.arena.constant(Constant::Pi)?;
        let deg_factor = rcx.arena.mul(vec![deg_rat, pi])?;
        let theta_rad = rcx.arena.mul(vec![theta_expr, deg_factor])?;
        let sin_t = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![theta_rad])?;
        let cos_t = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![theta_rad])?;
        let num_b = rcx.arena.mul(vec![r_of_theta, deg_factor, cos_t])?;
        let den_b = rcx.arena.mul(vec![r_of_theta, deg_factor, sin_t])?;
        (sin_t, cos_t, num_b, den_b)
    } else {
        let sin_t = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![theta_expr])?;
        let cos_t = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![theta_expr])?;
        let num_b = rcx.arena.mul(vec![r_of_theta, cos_t])?;
        let den_b = rcx.arena.mul(vec![r_of_theta, sin_t])?;
        (sin_t, cos_t, num_b, den_b)
    };

    let num_a = rcx.arena.mul(vec![r_prime, sin_t])?;
    let numer = rcx.arena.add(vec![num_a, num_b])?;

    let den_a = rcx.arena.mul(vec![r_prime, cos_t])?;
    let denom = rcx.arena.sub(den_a, den_b)?;

    let raw_slope = rcx.arena.div(numer, denom)?;
    record_step(
        rcx,
        "calc.polar_slope",
        StepLevel::Engineer,
        r_of_theta,
        raw_slope,
        SmallVec::new(),
    );

    simplify(rcx, raw_slope, SimplifyGoal::Auto)
}

/// Returns `true` if `expr` contains a forward trigonometric function (`sin`, `cos`, `tan`) of a
/// symbolic variable scaled by the `π/180` degree-conversion factor (ADR-0008).
///
/// Because `mathrix-ir::lower` inserts `(1/180) * pi` inside forward trig calls when
/// [`mathrix_ir::AngleMode::Degree`] is active, calling this on the lowered input tells the UI
/// and worker when to display the calm `"Switch to radians"` chip without false positives on
/// constant angles like `sin(30°)` or radian expressions like `sin(pi*x/6)`.
pub fn used_degree_trig_in_calculus(arena: &Arena, expr: ExprId) -> bool {
    let mut visited = FxHashSet::default();
    let deg_rat = Rational::from_i64_pair(1, 180).expect("1/180 is valid");
    has_degree_trig_var_rec(arena, expr, &deg_rat, &mut visited)
}

/// Returns `true` if `expr` contains any forward trig function (`sin`, `cos`, `tan`) whose
/// argument depends on `var`.
pub fn has_trig_of_var(arena: &Arena, expr: ExprId, var: SymbolId) -> bool {
    let mut visited = FxHashSet::default();
    let mut dep_memo = FxHashMap::default();
    has_trig_of_var_rec(arena, expr, var, &mut visited, &mut dep_memo)
}

fn has_trig_of_var_rec(
    arena: &Arena,
    id: ExprId,
    var: SymbolId,
    visited: &mut FxHashSet<ExprId>,
    dep_memo: &mut FxHashMap<ExprId, bool>,
) -> bool {
    if !visited.insert(id) {
        return false;
    }
    match arena.get(id) {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Matrix { .. }
        | Node::Str(_) => false,
        Node::Add(xs) | Node::Mul(xs) => xs
            .iter()
            .any(|&c| has_trig_of_var_rec(arena, c, var, visited, dep_memo)),
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            has_trig_of_var_rec(arena, *a, var, visited, dep_memo)
                || has_trig_of_var_rec(arena, *b, var, visited, dep_memo)
        }
        Node::Apply(Func::Builtin(bf), args) => {
            if bf.is_forward_trig()
                && args
                    .first()
                    .is_some_and(|&arg| depends_on_memo(arena, arg, var, dep_memo))
            {
                return true;
            }
            args.iter()
                .any(|&a| has_trig_of_var_rec(arena, a, var, visited, dep_memo))
        }
        Node::Apply(Func::User(_), args) => args
            .iter()
            .any(|&a| has_trig_of_var_rec(arena, a, var, visited, dep_memo)),
    }
}

fn has_degree_trig_var_rec(
    arena: &Arena,
    id: ExprId,
    deg_rat: &Rational,
    visited: &mut FxHashSet<ExprId>,
) -> bool {
    if !visited.insert(id) {
        return false;
    }
    match arena.get(id) {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Matrix { .. }
        | Node::Str(_) => false,
        Node::Add(xs) | Node::Mul(xs) => xs
            .iter()
            .any(|&c| has_degree_trig_var_rec(arena, c, deg_rat, visited)),
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            has_degree_trig_var_rec(arena, *a, deg_rat, visited)
                || has_degree_trig_var_rec(arena, *b, deg_rat, visited)
        }
        Node::Apply(Func::Builtin(bf), args) => {
            if bf.is_forward_trig()
                && let Some(&arg) = args.first()
                && contains_any_symbol(arena, arg)
                && contains_deg_factor(arena, arg, deg_rat)
            {
                return true;
            }
            args.iter()
                .any(|&a| has_degree_trig_var_rec(arena, a, deg_rat, visited))
        }
        Node::Apply(Func::User(_), args) => args
            .iter()
            .any(|&a| has_degree_trig_var_rec(arena, a, deg_rat, visited)),
    }
}

fn contains_any_symbol(arena: &Arena, id: ExprId) -> bool {
    let mut visited = FxHashSet::default();
    contains_any_symbol_rec(arena, id, &mut visited)
}

fn contains_any_symbol_rec(arena: &Arena, id: ExprId, visited: &mut FxHashSet<ExprId>) -> bool {
    if !visited.insert(id) {
        return false;
    }
    match arena.get(id) {
        Node::Symbol(_) => true,
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => false,
        Node::Matrix { entries, .. } => entries
            .iter()
            .any(|&c| contains_any_symbol_rec(arena, c, visited)),
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => xs
            .iter()
            .any(|&c| contains_any_symbol_rec(arena, c, visited)),
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            contains_any_symbol_rec(arena, *a, visited)
                || contains_any_symbol_rec(arena, *b, visited)
        }
    }
}

fn contains_deg_factor(arena: &Arena, id: ExprId, deg_rat: &Rational) -> bool {
    match arena.get(id) {
        Node::Mul(xs) => {
            let has_pi = xs
                .iter()
                .any(|&c| matches!(arena.get(c), Node::Constant(Constant::Pi)));
            let has_inv_180 = xs
                .iter()
                .any(|&c| matches!(arena.get(c), Node::Rational(r) if r == deg_rat));
            (has_pi && has_inv_180) || xs.iter().any(|&c| contains_deg_factor(arena, c, deg_rat))
        }
        Node::Add(xs) | Node::Apply(_, xs) => {
            xs.iter().any(|&c| contains_deg_factor(arena, c, deg_rat))
        }
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            contains_deg_factor(arena, *a, deg_rat) || contains_deg_factor(arena, *b, deg_rat)
        }
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Matrix { .. }
        | Node::Str(_) => false,
    }
}

fn depends_on(arena: &Arena, id: ExprId, var: SymbolId) -> bool {
    let mut memo = FxHashMap::default();
    depends_on_memo(arena, id, var, &mut memo)
}

fn depends_on_memo(
    arena: &Arena,
    id: ExprId,
    var: SymbolId,
    memo: &mut FxHashMap<ExprId, bool>,
) -> bool {
    if let Some(&res) = memo.get(&id) {
        return res;
    }
    let res = match arena.get(id) {
        Node::Symbol(s) => *s == var,
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => false,
        Node::Matrix { entries, .. } => entries
            .iter()
            .any(|&c| depends_on_memo(arena, c, var, memo)),
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
            xs.iter().any(|&c| depends_on_memo(arena, c, var, memo))
        }
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            depends_on_memo(arena, *a, var, memo) || depends_on_memo(arena, *b, var, memo)
        }
    };
    memo.insert(id, res);
    res
}

fn make_diff_node(
    arena: &mut Arena,
    expr: ExprId,
    var_expr: ExprId,
) -> Result<ExprId, Interrupted> {
    arena.apply_builtin(BuiltinFn::Diff, vec![expr, var_expr])
}

fn record_step(
    rcx: &mut RewriteCtx<'_>,
    rule_key: &'static str,
    level: StepLevel,
    before: ExprId,
    after: ExprId,
    assumptions: SmallVec<[Assume; 2]>,
) {
    for a in &assumptions {
        rcx.record_assumption(a.clone());
    }
    if rcx.sink.enabled() && before != after {
        rcx.sink.record(Step {
            rule: RuleId(rule_key),
            kind: StepKind::Rewrite,
            path: ExprPath::root(),
            before,
            after,
            why: Template::simple(rule_key),
            level,
            assumptions,
            children: Vec::new(),
        });
    }
}

fn diff_rec(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    var_expr: ExprId,
) -> Result<ExprId, Interrupted> {
    rcx.tick()?;

    // 1. Constant rule: expressions free of `var` differentiate to 0.
    if !depends_on(rcx.arena, expr, var) {
        let zero = rcx.arena.int(0i64)?;
        if rcx.sink.enabled() {
            let before = make_diff_node(rcx.arena, expr, var_expr)?;
            record_step(
                rcx,
                "calc.diff_const",
                StepLevel::Student,
                before,
                zero,
                SmallVec::new(),
            );
        }
        return Ok(zero);
    }

    match rcx.arena.get(expr).clone() {
        // 2. Variable rule: d/dx (x) = 1.
        Node::Symbol(s) if s == var => {
            let one = rcx.arena.int(1i64)?;
            if rcx.sink.enabled() {
                let before = make_diff_node(rcx.arena, expr, var_expr)?;
                record_step(
                    rcx,
                    "calc.diff_var",
                    StepLevel::Student,
                    before,
                    one,
                    SmallVec::new(),
                );
            }
            Ok(one)
        }
        // 3. Sum / linearity rule: (f + g)' = f' + g'.
        Node::Add(terms) => {
            if rcx.sink.enabled() {
                let before = make_diff_node(rcx.arena, expr, var_expr)?;
                let mut sym_terms = Vec::with_capacity(terms.len());
                for &t in &terms {
                    sym_terms.push(make_diff_node(rcx.arena, t, var_expr)?);
                }
                let after = rcx.arena.add(sym_terms)?;
                record_step(
                    rcx,
                    "calc.diff_sum",
                    StepLevel::Standard,
                    before,
                    after,
                    SmallVec::new(),
                );
            }
            let mut d_terms = Vec::with_capacity(terms.len());
            for &t in &terms {
                d_terms.push(diff_rec(rcx, t, var, var_expr)?);
            }
            rcx.arena.add(d_terms)
        }
        // 4. Constant multiple, quotient, and product rules.
        Node::Mul(factors) => diff_mul(rcx, expr, &factors, var, var_expr),
        // 5. Power, exponential, and general logarithmic differentiation rules.
        Node::Pow(base, exp) => diff_pow(rcx, expr, base, exp, var, var_expr),
        // 6. Built-in function rules + chain rule.
        Node::Apply(Func::Builtin(bf), args) => diff_builtin(rcx, expr, bf, &args, var, var_expr),
        // 7. Equalities differentiate both sides; inequalities and uninterpreted user functions
        //    stay honestly symbolic (`diff(f(x) <= g(x), x)` does NOT preserve the inequality).
        Node::Rel(RelOp::Eq, lhs, rhs) => {
            let dl = diff_rec(rcx, lhs, var, var_expr)?;
            let dr = diff_rec(rcx, rhs, var, var_expr)?;
            rcx.arena.rel(RelOp::Eq, dl, dr)
        }
        Node::Rel(_, _, _)
        | Node::Apply(Func::User(_), _)
        | Node::Symbol(_)
        | Node::Integer(_)
        | Node::Rational(_)
        | Node::Constant(_)
        | Node::Matrix { .. }
        | Node::Str(_) => make_diff_node(rcx.arena, expr, var_expr),
    }
}

fn diff_mul(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    factors: &[ExprId],
    var: SymbolId,
    var_expr: ExprId,
) -> Result<ExprId, Interrupted> {
    let mut consts = Vec::new();
    let mut vars = Vec::new();
    for &f in factors {
        if depends_on(rcx.arena, f, var) {
            vars.push(f);
        } else {
            consts.push(f);
        }
    }

    // 4a. Constant multiple rule: (c * f)' = c * f'.
    if !consts.is_empty() {
        let c_expr = rcx.arena.mul(consts)?;
        let v_expr = rcx.arena.mul(vars)?;
        if rcx.sink.enabled() {
            let before = make_diff_node(rcx.arena, expr, var_expr)?;
            let dv_sym = make_diff_node(rcx.arena, v_expr, var_expr)?;
            let after = rcx.arena.mul(vec![c_expr, dv_sym])?;
            record_step(
                rcx,
                "calc.diff_const_mul",
                StepLevel::Student,
                before,
                after,
                SmallVec::new(),
            );
        }
        let dv = diff_rec(rcx, v_expr, var, var_expr)?;
        return rcx.arena.mul(vec![c_expr, dv]);
    }

    // 4b. Quotient rule when factors split cleanly into numerator u and denominator v:
    //     (u / v)' = (u' * v - u * v') / v^2.
    let mut num_factors = Vec::new();
    let mut den_factors = Vec::new();
    for &f in &vars {
        if let Some(den_piece) = extract_negative_int_power(rcx.arena, f)? {
            den_factors.push(den_piece);
        } else {
            num_factors.push(f);
        }
    }
    if !num_factors.is_empty() && !den_factors.is_empty() {
        let u = rcx.arena.mul(num_factors)?;
        let v = rcx.arena.mul(den_factors)?;
        let two = rcx.arena.int(2i64)?;
        let v_sq = rcx.arena.pow(v, two)?;
        if rcx.sink.enabled() {
            let before = make_diff_node(rcx.arena, expr, var_expr)?;
            let du_sym = make_diff_node(rcx.arena, u, var_expr)?;
            let dv_sym = make_diff_node(rcx.arena, v, var_expr)?;
            let t1 = rcx.arena.mul(vec![du_sym, v])?;
            let t2 = rcx.arena.mul(vec![u, dv_sym])?;
            let num_sym = rcx.arena.sub(t1, t2)?;
            let after = rcx.arena.div(num_sym, v_sq)?;
            record_step(
                rcx,
                "calc.diff_quotient",
                StepLevel::Engineer,
                before,
                after,
                SmallVec::new(),
            );
        }
        let du = diff_rec(rcx, u, var, var_expr)?;
        let dv = diff_rec(rcx, v, var, var_expr)?;
        let t1 = rcx.arena.mul(vec![du, v])?;
        let t2 = rcx.arena.mul(vec![u, dv])?;
        let numer = rcx.arena.sub(t1, t2)?;
        return rcx.arena.div(numer, v_sq);
    }

    // 4c. General n-ary product rule: (f_0 * ... * f_{k-1})' = sum_i (f_0 * ... * f_i' * ...).
    if rcx.sink.enabled() {
        let before = make_diff_node(rcx.arena, expr, var_expr)?;
        let mut sym_sum = Vec::with_capacity(vars.len());
        for i in 0..vars.len() {
            let mut prod = Vec::with_capacity(vars.len());
            for (j, &fj) in vars.iter().enumerate() {
                if i == j {
                    prod.push(make_diff_node(rcx.arena, fj, var_expr)?);
                } else {
                    prod.push(fj);
                }
            }
            sym_sum.push(rcx.arena.mul(prod)?);
        }
        let after = rcx.arena.add(sym_sum)?;
        record_step(
            rcx,
            "calc.diff_product",
            StepLevel::Engineer,
            before,
            after,
            SmallVec::new(),
        );
    }

    let mut d_vars = Vec::with_capacity(vars.len());
    for &f in &vars {
        d_vars.push(diff_rec(rcx, f, var, var_expr)?);
    }

    let mut sum_terms = Vec::with_capacity(vars.len());
    for (i, &df_i) in d_vars.iter().enumerate() {
        let mut prod = Vec::with_capacity(vars.len());
        for (j, &fj) in vars.iter().enumerate() {
            if i == j {
                prod.push(df_i);
            } else {
                prod.push(fj);
            }
        }
        sum_terms.push(rcx.arena.mul(prod)?);
    }
    rcx.arena.add(sum_terms)
}

fn extract_negative_int_power(
    arena: &mut Arena,
    id: ExprId,
) -> Result<Option<ExprId>, Interrupted> {
    let Node::Pow(base, exp) = arena.get(id).clone() else {
        return Ok(None);
    };
    let Node::Integer(k) = arena.get(exp).clone() else {
        return Ok(None);
    };
    if !k.is_negative() {
        return Ok(None);
    }
    let pos_k = -k;
    if pos_k.is_one() {
        Ok(Some(base))
    } else {
        let pos_exp = arena.int(pos_k)?;
        Ok(Some(arena.pow(base, pos_exp)?))
    }
}

fn diff_pow(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    base: ExprId,
    exp: ExprId,
    var: SymbolId,
    var_expr: ExprId,
) -> Result<ExprId, Interrupted> {
    let base_dep = depends_on(rcx.arena, base, var);
    let exp_dep = depends_on(rcx.arena, exp, var);

    // 5a. Power rule: (u^c)' = c * u^(c - 1) * u'.
    if base_dep && !exp_dep {
        if matches!(rcx.arena.get(exp), Node::Integer(i) if i.is_zero()) {
            let zero = rcx.arena.int(0i64)?;
            if rcx.sink.enabled() {
                let before = make_diff_node(rcx.arena, expr, var_expr)?;
                record_step(
                    rcx,
                    "calc.diff_const",
                    StepLevel::Student,
                    before,
                    zero,
                    SmallVec::new(),
                );
            }
            return Ok(zero);
        }

        let exp_minus_1 = subtract_one_exact(rcx.arena, exp)?;
        let pow_reduced = rcx.arena.pow(base, exp_minus_1)?;
        let outer = rcx.arena.mul(vec![exp, pow_reduced])?;

        if base == var_expr {
            if rcx.sink.enabled() {
                let before = make_diff_node(rcx.arena, expr, var_expr)?;
                record_step(
                    rcx,
                    "calc.diff_power",
                    StepLevel::Standard,
                    before,
                    outer,
                    SmallVec::new(),
                );
            }
            return Ok(outer);
        }

        if rcx.sink.enabled() {
            let before = make_diff_node(rcx.arena, expr, var_expr)?;
            let du_sym = make_diff_node(rcx.arena, base, var_expr)?;
            let after = rcx.arena.mul(vec![outer, du_sym])?;
            record_step(
                rcx,
                "calc.diff_power",
                StepLevel::Standard,
                before,
                after,
                SmallVec::new(),
            );
        }
        let du = diff_rec(rcx, base, var, var_expr)?;
        return rcx.arena.mul(vec![outer, du]);
    }

    // 5b. Constant-base exponential: (a^v)' = a^v * ln(a) * v' (and (e^v)' = e^v * v').
    if !base_dep && exp_dep {
        let is_e = matches!(rcx.arena.get(base), Node::Constant(Constant::E));
        let outer = if is_e {
            expr
        } else {
            let ln_a = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![base])?;
            rcx.arena.mul(vec![expr, ln_a])?
        };
        return apply_chain_step(rcx, expr, exp, outer, "calc.diff_exp_ln", var, var_expr);
    }

    // 5c. General power f^g (both base and exponent depend on var):
    //     (f^g)' = f^g * (g' * ln(f) + g * f' / f).
    let ln_base = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![base])?;
    let mut assumptions = SmallVec::new();
    assumptions.push(Assume::Positive(base));
    if rcx.sink.enabled() {
        let before = make_diff_node(rcx.arena, expr, var_expr)?;
        let df_sym = make_diff_node(rcx.arena, base, var_expr)?;
        let dg_sym = make_diff_node(rcx.arena, exp, var_expr)?;
        let t1 = rcx.arena.mul(vec![dg_sym, ln_base])?;
        let df_over_f = rcx.arena.div(df_sym, base)?;
        let t2 = rcx.arena.mul(vec![exp, df_over_f])?;
        let sum = rcx.arena.add(vec![t1, t2])?;
        let after = rcx.arena.mul(vec![expr, sum])?;
        record_step(
            rcx,
            "calc.diff_gen_power",
            StepLevel::Engineer,
            before,
            after,
            assumptions,
        );
    } else {
        rcx.record_assumption(Assume::Positive(base));
    }

    let df = diff_rec(rcx, base, var, var_expr)?;
    let dg = diff_rec(rcx, exp, var, var_expr)?;
    let t1 = rcx.arena.mul(vec![dg, ln_base])?;
    let df_over_f = rcx.arena.div(df, base)?;
    let t2 = rcx.arena.mul(vec![exp, df_over_f])?;
    let sum = rcx.arena.add(vec![t1, t2])?;
    rcx.arena.mul(vec![expr, sum])
}

fn subtract_one_exact(arena: &mut Arena, exp: ExprId) -> Result<ExprId, Interrupted> {
    match arena.get(exp).clone() {
        Node::Integer(i) => arena.int(i - Integer::one()),
        Node::Rational(r) => arena.rat(r - Rational::one()),
        _ => {
            let one = arena.int(1i64)?;
            arena.sub(exp, one)
        }
    }
}

fn diff_builtin(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    bf: BuiltinFn,
    args: &[ExprId],
    var: SymbolId,
    var_expr: ExprId,
) -> Result<ExprId, Interrupted> {
    match (bf, args) {
        (BuiltinFn::Sin, [u]) => {
            let outer = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![*u])?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Cos, [u]) => {
            let sin_u = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![*u])?;
            let outer = rcx.arena.neg(sin_u)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Tan, [u]) => {
            let cos_u = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![*u])?;
            let neg_two = rcx.arena.int(-2i64)?;
            let outer = rcx.arena.pow(cos_u, neg_two)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Cot, [u]) => {
            let sin_u = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![*u])?;
            let neg_two = rcx.arena.int(-2i64)?;
            let csc2 = rcx.arena.pow(sin_u, neg_two)?;
            let outer = rcx.arena.neg(csc2)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Asin, [u]) => {
            let one = rcx.arena.int(1i64)?;
            let two = rcx.arena.int(2i64)?;
            let u2 = rcx.arena.pow(*u, two)?;
            let rad = rcx.arena.sub(one, u2)?;
            let neg_half = rcx
                .arena
                .rat(Rational::from_i64_pair(-1, 2).expect("-1/2"))?;
            let outer = rcx.arena.pow(rad, neg_half)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Acos, [u]) => {
            let one = rcx.arena.int(1i64)?;
            let two = rcx.arena.int(2i64)?;
            let u2 = rcx.arena.pow(*u, two)?;
            let rad = rcx.arena.sub(one, u2)?;
            let neg_half = rcx
                .arena
                .rat(Rational::from_i64_pair(-1, 2).expect("-1/2"))?;
            let inv_s = rcx.arena.pow(rad, neg_half)?;
            let outer = rcx.arena.neg(inv_s)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Atan, [u]) => {
            let one = rcx.arena.int(1i64)?;
            let two = rcx.arena.int(2i64)?;
            let u2 = rcx.arena.pow(*u, two)?;
            let den = rcx.arena.add(vec![one, u2])?;
            let neg_one = rcx.arena.int(-1i64)?;
            let outer = rcx.arena.pow(den, neg_one)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Sinh, [u]) => {
            let outer = rcx.arena.apply_builtin(BuiltinFn::Cosh, vec![*u])?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Cosh, [u]) => {
            let outer = rcx.arena.apply_builtin(BuiltinFn::Sinh, vec![*u])?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Tanh, [u]) => {
            let cosh_u = rcx.arena.apply_builtin(BuiltinFn::Cosh, vec![*u])?;
            let neg_two = rcx.arena.int(-2i64)?;
            let outer = rcx.arena.pow(cosh_u, neg_two)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_trig", var, var_expr)
        }
        (BuiltinFn::Exp, [u]) => {
            apply_chain_step(rcx, expr, *u, expr, "calc.diff_exp_ln", var, var_expr)
        }
        (BuiltinFn::Ln, [u]) => {
            let neg_one = rcx.arena.int(-1i64)?;
            let outer = rcx.arena.pow(*u, neg_one)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_exp_ln", var, var_expr)
        }
        (BuiltinFn::Log10, [u]) => {
            let ten = rcx.arena.int(10i64)?;
            let ln10 = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![ten])?;
            let denom = rcx.arena.mul(vec![*u, ln10])?;
            let neg_one = rcx.arena.int(-1i64)?;
            let outer = rcx.arena.pow(denom, neg_one)?;
            apply_chain_step(rcx, expr, *u, outer, "calc.diff_exp_ln", var, var_expr)
        }
        (BuiltinFn::LogBase, [b, u]) => {
            if depends_on(rcx.arena, *b, var) {
                // Change of base: log(b, u) = ln(u) / ln(b).
                let ln_u = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![*u])?;
                let ln_b = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![*b])?;
                let rewritten = rcx.arena.div(ln_u, ln_b)?;
                diff_rec(rcx, rewritten, var, var_expr)
            } else {
                let ln_b = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![*b])?;
                let denom = rcx.arena.mul(vec![*u, ln_b])?;
                let neg_one = rcx.arena.int(-1i64)?;
                let outer = rcx.arena.pow(denom, neg_one)?;
                apply_chain_step(rcx, expr, *u, outer, "calc.diff_exp_ln", var, var_expr)
            }
        }
        (BuiltinFn::Abs, [u]) => {
            let abs_u = rcx.arena.apply_builtin(BuiltinFn::Abs, vec![*u])?;
            let outer = rcx.arena.div(*u, abs_u)?;
            rcx.record_assumption(Assume::NonZero(*u));
            apply_chain_step_with_assumptions(
                rcx,
                expr,
                *u,
                outer,
                "calc.diff_abs",
                SmallVec::from_iter([Assume::NonZero(*u)]),
                var,
                var_expr,
            )
        }
        (BuiltinFn::Expand | BuiltinFn::Simplify, [inner]) => diff_rec(rcx, *inner, var, var_expr),
        (BuiltinFn::Diff, _) => {
            let evaluated = eval_diff_calls(rcx, expr)?;
            if evaluated == expr {
                make_diff_node(rcx.arena, expr, var_expr)
            } else {
                diff_rec(rcx, evaluated, var, var_expr)
            }
        }
        _ => make_diff_node(rcx.arena, expr, var_expr),
    }
}

fn apply_chain_step(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    inner: ExprId,
    outer_deriv: ExprId,
    base_rule: &'static str,
    var: SymbolId,
    var_expr: ExprId,
) -> Result<ExprId, Interrupted> {
    apply_chain_step_with_assumptions(
        rcx,
        expr,
        inner,
        outer_deriv,
        base_rule,
        SmallVec::new(),
        var,
        var_expr,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_chain_step_with_assumptions(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    inner: ExprId,
    outer_deriv: ExprId,
    base_rule: &'static str,
    assumptions: SmallVec<[Assume; 2]>,
    var: SymbolId,
    var_expr: ExprId,
) -> Result<ExprId, Interrupted> {
    if inner == var_expr {
        if rcx.sink.enabled() {
            let before = make_diff_node(rcx.arena, expr, var_expr)?;
            record_step(
                rcx,
                base_rule,
                StepLevel::Standard,
                before,
                outer_deriv,
                assumptions,
            );
        }
        return Ok(outer_deriv);
    }

    if rcx.sink.enabled() {
        let before = make_diff_node(rcx.arena, expr, var_expr)?;
        let du_sym = make_diff_node(rcx.arena, inner, var_expr)?;
        let after = rcx.arena.mul(vec![outer_deriv, du_sym])?;
        record_step(
            rcx,
            "calc.diff_chain",
            StepLevel::Engineer,
            before,
            after,
            assumptions,
        );
    }
    let du = diff_rec(rcx, inner, var, var_expr)?;
    rcx.arena.mul(vec![outer_deriv, du])
}

#[cfg(test)]
mod tests {
    use mathrix_ir::{
        AngleMode, Arena, Budget, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower,
        to_display,
    };
    use mathrix_num::{Ball, Precision, Rational};
    use mathrix_simplify::eval_ball;
    use mathrix_steps::{Lang, Localizer, NoopSink, TraceSink};
    use mathrix_syntax::{ParseConfig, parse, print_code};
    use proptest::prelude::*;
    use rustc_hash::FxHashMap;

    use super::*;

    fn diff_expr(
        src: &str,
        var_name: &str,
        angle: AngleMode,
    ) -> (Arena, SymbolTable, ExprId, ExprId, TraceSink) {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext {
            angle,
            ..EvalContext::default()
        };
        let parsed = parse(src, &ParseConfig::default());
        assert!(
            !parsed.ast.has_errors(),
            "parse error on `{src}`: {:?}",
            parsed.diagnostics
        );
        let input_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let var = syms.intern(var_name);
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = TraceSink::default();
        let out_id = {
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            diff(&mut rcx, input_id, var).unwrap()
        };
        (arena, syms, input_id, out_id, sink)
    }

    /// Numerically cross-checks symbolic `deriv_id` against central difference
    /// `(f(x0 + h) - f(x0 - h)) / (2*h)` using rigorous arbitrary-precision `Ball` arithmetic.
    fn assert_matches_central_diff(
        arena: &Arena,
        syms: &SymbolTable,
        f_id: ExprId,
        df_id: ExprId,
        var_name: &str,
        x0: &Rational,
    ) {
        let prec = Precision::clamped(160);
        let var = syms.get(var_name).expect("variable must exist");
        let h = Rational::from_i64_pair(1, 1_000_000).unwrap();
        let two_h = Rational::from_i64_pair(1, 500_000).unwrap();

        let x_plus = x0.clone() + h.clone();
        let x_minus = x0.clone() - h;

        let mut env_p = FxHashMap::default();
        env_p.insert(var, Ball::from_rational(&x_plus, prec));
        let mut env_m = FxHashMap::default();
        env_m.insert(var, Ball::from_rational(&x_minus, prec));
        let mut env_0 = FxHashMap::default();
        env_0.insert(var, Ball::from_rational(x0, prec));

        let fp = eval_ball(arena, f_id, &env_p, prec).expect("f(x+h) must evaluate");
        let fm = eval_ball(arena, f_id, &env_m, prec).expect("f(x-h) must evaluate");
        let num_deriv = fp
            .sub(&fm, prec)
            .div(&Ball::from_rational(&two_h, prec), prec)
            .expect("2h is nonzero");

        let sym_deriv = eval_ball(arena, df_id, &env_0, prec).expect("f'(x0) must evaluate");
        let err = sym_deriv.sub(&num_deriv, prec).abs();
        let tol = Ball::from_rational(&Rational::from_i64_pair(1, 100_000).unwrap(), prec);
        assert!(
            tol.sub(&err, prec).is_strictly_positive(),
            "symbolic derivative mismatch at x0={x0}: sym={sym_deriv:?}, num={num_deriv:?}"
        );
    }

    #[test]
    fn derivatives_verified_against_central_difference_balls() {
        let cases = [
            ("x^3 * sin(x)", "x", AngleMode::Radian, (3, 2)),
            ("ln(x^2 + 1)", "x", AngleMode::Radian, (7, 5)),
            ("exp(2*x)", "x", AngleMode::Radian, (1, 2)),
            ("(x^2 + 1) / (x - 1)", "x", AngleMode::Radian, (5, 2)),
            ("x^x", "x", AngleMode::Radian, (3, 2)),
            ("sin(x)", "x", AngleMode::Radian, (7, 10)),
            ("sin(x)", "x", AngleMode::Degree, (30, 1)),
            ("cos(2*x)", "x", AngleMode::Degree, (15, 1)),
            ("tan(x)", "x", AngleMode::Radian, (1, 2)),
            ("log(x)", "x", AngleMode::Radian, (3, 1)),
            ("abs(2*x - 1)", "x", AngleMode::Radian, (2, 1)),
            ("2^x", "x", AngleMode::Radian, (3, 2)),
            ("sqrt(x^2 + 1)", "x", AngleMode::Radian, (4, 3)),
        ];

        for (src, var, angle, (xn, xd)) in cases {
            let (arena, syms, f_id, df_id, sink) = diff_expr(src, var, angle);
            assert!(!sink.steps.is_empty(), "expected steps for `{src}`");
            let x0 = Rational::from_i64_pair(xn, xd).unwrap();
            assert_matches_central_diff(&arena, &syms, f_id, df_id, var, &x0);
        }
    }

    #[test]
    fn ti_nspire_degree_mode_chain_factor_and_detection() {
        let (arena_deg, syms_deg, in_deg, out_deg, sink_deg) =
            diff_expr("sin(x)", "x", AngleMode::Degree);
        assert!(used_degree_trig_in_calculus(&arena_deg, in_deg));
        let code_deg = print_code(&to_display(
            &arena_deg,
            &syms_deg,
            out_deg,
            &DisplayOptions::default(),
        ));
        // Must contain the π/180 chain factor and cos(π*x/180).
        assert!(
            code_deg.contains("180") && code_deg.contains("pi") && code_deg.contains("cos"),
            "unexpected degree derivative: {code_deg}"
        );
        assert!(
            sink_deg
                .steps
                .iter()
                .any(|s| s.rule == RuleId("calc.diff_chain")),
            "expected chain rule step in degree mode"
        );

        // Radian mode must NOT trigger the degree hint and gives clean `cos(x)`.
        let (arena_rad, syms_rad, in_rad, out_rad, _) = diff_expr("sin(x)", "x", AngleMode::Radian);
        assert!(!used_degree_trig_in_calculus(&arena_rad, in_rad));
        let code_rad = print_code(&to_display(
            &arena_rad,
            &syms_rad,
            out_rad,
            &DisplayOptions::default(),
        ));
        assert_eq!(code_rad, "cos(x)");

        // Constant angle `sin(30°)` has no symbol, so it must NOT trigger the calculus warning.
        let mut syms_c = SymbolTable::new();
        let mut arena_c = Arena::default();
        let parsed_c = parse("sin(30°)", &ParseConfig::default());
        let id_c = lower(
            &parsed_c.ast,
            &mut arena_c,
            &mut syms_c,
            &EvalContext {
                angle: AngleMode::Degree,
                ..EvalContext::default()
            },
        )
        .unwrap();
        assert!(!used_degree_trig_in_calculus(&arena_c, id_c));
    }

    #[test]
    fn polar_cardioid_slope_matches_exact_geometry() {
        // Cardioid r = 1 + cos(theta):
        // At theta = pi/2: r = 1, r' = -1 => dy/dx = (-1*1 + 1*0) / (-1*0 - 1*1) = 1.
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let parsed = parse("1 + cos(theta)", &ParseConfig::default());
        let r_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let theta = syms.intern("theta");

        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = TraceSink::default();
        let slope_id = {
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            polar_slope(&mut rcx, r_id, theta).unwrap()
        };
        assert!(
            sink.steps
                .iter()
                .any(|s| s.rule == RuleId("calc.polar_slope"))
        );

        let prec = Precision::clamped(128);
        let pi_over_2 = Ball::pi(prec)
            .div(&Ball::from_i64(2), prec)
            .expect("div by 2");
        let mut env = FxHashMap::default();
        env.insert(theta, pi_over_2);
        let val = eval_ball(&arena, slope_id, &env, prec).unwrap();
        assert!(
            val.sub(&Ball::one(), prec).contains_zero(),
            "cardioid slope at pi/2 must equal 1, got {val:?}"
        );
    }

    #[test]
    fn eval_diff_calls_handles_first_and_higher_orders() {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;

        let p1 = parse("diff(x^4, x, 2)", &ParseConfig::default());
        let id1 = lower(&p1.ast, &mut arena, &mut syms, &ctx).unwrap();
        let out1 = {
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            eval_diff_calls(&mut rcx, id1).unwrap()
        };
        let code1 = print_code(&to_display(&arena, &syms, out1, &DisplayOptions::default()));
        assert_eq!(code1, "12*x^2");
    }

    #[test]
    fn cooperative_cancellation_stops_diff_immediately() {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let parsed = parse("x^3 * sin(x)", &ParseConfig::default());
        let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let x = syms.intern("x");

        let budget = Budget::default();
        let cancel = CancelToken::new();
        cancel.cancel();
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        assert_eq!(diff(&mut rcx, id, x), Err(Interrupted::Cancelled));
    }

    #[test]
    fn all_sprint2_calc_rule_ids_render_in_en_and_tr() {
        let fmt_expr = |_id: ExprId| "x".to_owned();
        for lang in [Lang::En, Lang::Tr] {
            let loc = Localizer::load(lang);
            for &rule in SPRINT2_CALC_RULE_IDS {
                assert!(
                    loc.raw_template(rule.as_str()).is_some(),
                    "missing [steps] key `{}` in locale {lang:?}",
                    rule.as_str()
                );
                let rendered = loc.render(&Template::simple(rule.as_str()), &fmt_expr);
                assert!(!rendered.is_empty());
                assert_ne!(rendered, rule.as_str());
                assert!(
                    !rendered.contains('{') && !rendered.contains('}'),
                    "unresolved placeholder in `{}` ({lang:?}): {rendered}",
                    rule.as_str()
                );
            }
        }
    }

    #[test]
    fn adversarial_calculus_soundness_matrix() {
        let code_of = |src: &str, var: &str, angle: AngleMode| -> String {
            let (arena, syms, _, out, _) = diff_expr(src, var, angle);
            print_code(&to_display(&arena, &syms, out, &DisplayOptions::default()))
        };

        // Base-10 log(x) MUST differentiate to 1/(x*ln(10)), NEVER 1/x!
        let d_log = code_of("log(x)", "x", AngleMode::Radian);
        assert!(
            d_log.contains("ln(10)"),
            "diff(log(x), x) MUST contain ln(10), got `{d_log}`"
        );
        assert_ne!(d_log, "1/x");

        assert_eq!(code_of("42", "x", AngleMode::Radian), "0");
        assert_eq!(code_of("y", "x", AngleMode::Radian), "0");
        assert_eq!(code_of("x", "x", AngleMode::Radian), "1");
        assert_eq!(code_of("1/x", "x", AngleMode::Radian), "-(1/x^2)");
        assert_eq!(code_of("sqrt(x)", "x", AngleMode::Radian), "1/(2*sqrt(x))");
        assert_eq!(code_of("sin(30°)", "x", AngleMode::Radian), "0");
        assert_eq!(code_of("sin(30°)", "x", AngleMode::Degree), "0");

        // diff(abs(x), x) MUST NOT simplify to bogus `1`!
        let d_abs = code_of("abs(x)", "x", AngleMode::Radian);
        assert_eq!(d_abs, "x/abs(x)");

        // Degree-mode sin(x) derivative numerically verified at both x = 30 and x = 45.
        let (a_deg, s_deg, f_deg, df_deg, _) = diff_expr("sin(x)", "x", AngleMode::Degree);
        assert_matches_central_diff(&a_deg, &s_deg, f_deg, df_deg, "x", &Rational::from(30i64));
        assert_matches_central_diff(&a_deg, &s_deg, f_deg, df_deg, "x", &Rational::from(45i64));

        // Nested and higher-order derivatives: diff(diff(x^4, x), x), order 0, order 5, negative order.
        let run_eval_diff = |src: &str| -> String {
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext::default();
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;
            let p = parse(src, &ParseConfig::default());
            let id = lower(&p.ast, &mut arena, &mut syms, &ctx).unwrap();
            let out = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                eval_diff_calls(&mut rcx, id).unwrap()
            };
            print_code(&to_display(&arena, &syms, out, &DisplayOptions::default()))
        };
        assert_eq!(run_eval_diff("diff(diff(x^4, x), x)"), "12*x^2");
        assert_eq!(run_eval_diff("diff(x^4, x, 2)"), "12*x^2");
        assert_eq!(run_eval_diff("diff(x^4, x, 0)"), "x^4");
        assert_eq!(run_eval_diff("diff(x^4, x, 5)"), "0");
        assert_eq!(run_eval_diff("diff(x^4, x, -1)"), "diff(x^4, x, -1)");

        // Circle `r = 2` polar slope at theta = pi/4 must equal -1.
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let two = arena.int(2i64).unwrap();
        let theta = syms.intern("theta");
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let slope_id = {
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            polar_slope(&mut rcx, two, theta).unwrap()
        };
        let prec = Precision::clamped(128);
        let pi_over_4 = Ball::pi(prec)
            .div(&Ball::from_i64(4), prec)
            .expect("div by 4");
        let mut env = FxHashMap::default();
        env.insert(theta, pi_over_4);
        let val = eval_ball(&arena, slope_id, &env, prec).unwrap();
        assert!(
            val.add(&Ball::one(), prec).contains_zero(),
            "circle polar slope at pi/4 must equal -1, got {val:?}"
        );
    }

    #[test]
    fn audit_regressions_inequality_diff_and_degree_polar_slope() {
        // #11: Differentiating an inequality MUST stay honestly symbolic (NEVER `cos(x) <= 0`)!
        for ineq in ["sin(x) <= 1", "x^2 > 0", "x < 5", "x >= 1", "x != 0"] {
            let (arena, syms, _, out, _) = diff_expr(ineq, "x", AngleMode::Radian);
            let code = print_code(&to_display(&arena, &syms, out, &DisplayOptions::default()));
            assert!(
                code.starts_with("diff("),
                "inequality `{ineq}` must stay symbolic under diff, got `{code}`"
            );
        }
        // Equality still differentiates both sides cleanly.
        let (arena, syms, _, out_eq, _) = diff_expr("x^2 = 4", "x", AngleMode::Radian);
        let code_eq = print_code(&to_display(
            &arena,
            &syms,
            out_eq,
            &DisplayOptions::default(),
        ));
        assert_eq!(code_eq, "2*x = 0");

        // #13: Degree-mode `polar_slope` matches parametric `(y(θ+h)-y(θ-h))/(x(θ+h)-x(θ-h))`!
        for (src, deg_val) in [
            ("1 + cos(theta)", 30i64),
            ("1 + cos(theta)", 60),
            ("theta", 45),
            ("2 + sin(2*theta)", 30),
        ] {
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext {
                angle: AngleMode::Degree,
                ..EvalContext::default()
            };
            let parsed = parse(src, &ParseConfig::default());
            let r_expr = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
            let theta = syms.intern("theta");
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;
            let slope = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                polar_slope(&mut rcx, r_expr, theta).unwrap()
            };
            assert_polar_slope_matches_parametric(&arena, r_expr, slope, theta, deg_val, true);
        }
    }

    fn assert_polar_slope_matches_parametric(
        arena: &Arena,
        r_expr: ExprId,
        slope_expr: ExprId,
        theta: SymbolId,
        t_num: i64,
        degree_mode: bool,
    ) {
        let prec = Precision::clamped(160);
        let t0 = Ball::from_i64(t_num);
        let h = Ball::from_rational(&Rational::from_i64_pair(1, 1_000_000).unwrap(), prec);
        let deg_k = if degree_mode {
            Ball::pi(prec).div(&Ball::from_i64(180), prec).unwrap()
        } else {
            Ball::one()
        };

        let mut env0 = FxHashMap::default();
        env0.insert(theta, t0.clone());
        let Some(exact_slope) = eval_ball(arena, slope_expr, &env0, prec) else {
            return;
        };
        if !exact_slope.is_finite() {
            return;
        }

        let tp = t0.add(&h, prec);
        let tm = t0.sub(&h, prec);
        let mut env_p = FxHashMap::default();
        env_p.insert(theta, tp.clone());
        let mut env_m = FxHashMap::default();
        env_m.insert(theta, tm.clone());
        let (Some(rp), Some(rm)) = (
            eval_ball(arena, r_expr, &env_p, prec),
            eval_ball(arena, r_expr, &env_m, prec),
        ) else {
            return;
        };
        let ang_p = tp.mul(&deg_k, prec);
        let ang_m = tm.mul(&deg_k, prec);
        let xp = rp.mul(&ang_p.cos(prec), prec);
        let xm = rm.mul(&ang_m.cos(prec), prec);
        let yp = rp.mul(&ang_p.sin(prec), prec);
        let ym = rm.mul(&ang_m.sin(prec), prec);

        let dx = xp.sub(&xm, prec);
        let dy = yp.sub(&ym, prec);
        let Some(approx) = dy.div(&dx, prec) else {
            return;
        };
        if !approx.is_finite() {
            return;
        }
        let err = exact_slope.sub(&approx, prec).abs();
        let tol = Ball::from_rational(&Rational::from_i64_pair(1, 1_000).unwrap(), prec)
            .mul(&Ball::one().add(&exact_slope.abs(), prec), prec);
        assert!(
            err.sub(&tol, prec).is_strictly_negative(),
            "polar_slope mismatch (deg={degree_mode}, t={t_num}): exact={exact_slope:?}, approx={approx:?}"
        );
    }

    #[derive(Clone, Debug)]
    enum GenDiffExpr {
        Const(i8),
        Var,
        Add(Box<GenDiffExpr>, Box<GenDiffExpr>),
        Sub(Box<GenDiffExpr>, Box<GenDiffExpr>),
        Mul(Box<GenDiffExpr>, Box<GenDiffExpr>),
        Div(Box<GenDiffExpr>, Box<GenDiffExpr>),
        Sin(Box<GenDiffExpr>),
        Cos(Box<GenDiffExpr>),
        Exp(Box<GenDiffExpr>),
        LnPos(Box<GenDiffExpr>),
        SqrtPos(Box<GenDiffExpr>),
        Log10Pos(Box<GenDiffExpr>),
        PowInt(Box<GenDiffExpr>, i8),
    }

    impl GenDiffExpr {
        fn to_code(&self, var: &str) -> String {
            match self {
                Self::Const(c) => format!("({c})"),
                Self::Var => var.to_owned(),
                Self::Add(a, b) => format!("({} + {})", a.to_code(var), b.to_code(var)),
                Self::Sub(a, b) => format!("({} - {})", a.to_code(var), b.to_code(var)),
                Self::Mul(a, b) => format!("({} * {})", a.to_code(var), b.to_code(var)),
                Self::Div(a, b) => format!("({}) / (({})^2 + 2)", a.to_code(var), b.to_code(var)),
                Self::Sin(a) => format!("sin({})", a.to_code(var)),
                Self::Cos(a) => format!("cos({})", a.to_code(var)),
                Self::Exp(a) => format!("exp(({}) / 12)", a.to_code(var)),
                Self::LnPos(a) => format!("ln(({})^2 + 2)", a.to_code(var)),
                Self::SqrtPos(a) => format!("sqrt(({})^2 + 2)", a.to_code(var)),
                Self::Log10Pos(a) => format!("log(({})^2 + 2)", a.to_code(var)),
                Self::PowInt(a, k) => format!("({})^({k})", a.to_code(var)),
            }
        }
    }

    fn arb_diff_expr() -> impl Strategy<Value = GenDiffExpr> {
        let leaf = prop_oneof![
            (-4i8..=4).prop_map(GenDiffExpr::Const),
            Just(GenDiffExpr::Var)
        ];
        leaf.prop_recursive(3, 14, 2, |inner| {
            prop_oneof![
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenDiffExpr::Add(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenDiffExpr::Sub(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenDiffExpr::Mul(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenDiffExpr::Div(Box::new(a), Box::new(b))),
                inner.clone().prop_map(|a| GenDiffExpr::Sin(Box::new(a))),
                inner.clone().prop_map(|a| GenDiffExpr::Cos(Box::new(a))),
                inner.clone().prop_map(|a| GenDiffExpr::Exp(Box::new(a))),
                inner.clone().prop_map(|a| GenDiffExpr::LnPos(Box::new(a))),
                inner
                    .clone()
                    .prop_map(|a| GenDiffExpr::SqrtPos(Box::new(a))),
                inner
                    .clone()
                    .prop_map(|a| GenDiffExpr::Log10Pos(Box::new(a))),
                (inner, 1i8..=3).prop_map(|(a, k)| GenDiffExpr::PowInt(Box::new(a), k)),
            ]
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// 512 randomized symbolic differentiation cases across both `Radian` and `Degree` modes
        /// verified against 160-bit Ball central difference!
        #[test]
        fn prop_random_diff_matches_ball_central_difference(
            expr in arb_diff_expr(),
            deg in any::<bool>(),
            x0 in prop_oneof![Just(1i64), Just(2), Just(-1), Just(3)],
        ) {
            let angle = if deg { AngleMode::Degree } else { AngleMode::Radian };
            let code = expr.to_code("x");
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext {
                angle,
                ..EvalContext::default()
            };
            let parsed = parse(&code, &ParseConfig::default());
            let f_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
            let x_sym = syms.intern("x");
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;
            let df_id = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                let Ok(res) = diff(&mut rcx, f_id, x_sym) else {
                    return Ok(());
                };
                res
            };

            let prec = Precision::clamped(160);
            let pt = Ball::from_i64(x0);
            let h = Ball::from_rational(&Rational::from_i64_pair(1, 1_000_000).unwrap(), prec);
            let two_h = h.mul(&Ball::from_i64(2), prec);

            let mut env0 = FxHashMap::default();
            env0.insert(x_sym, pt.clone());
            let mut env_p = FxHashMap::default();
            env_p.insert(x_sym, pt.add(&h, prec));
            let mut env_m = FxHashMap::default();
            env_m.insert(x_sym, pt.sub(&h, prec));

            if let (Some(exact), Some(fp), Some(fm)) = (
                eval_ball(&arena, df_id, &env0, prec),
                eval_ball(&arena, f_id, &env_p, prec),
                eval_ball(&arena, f_id, &env_m, prec),
            ) && exact.is_finite()
                && fp.is_finite()
                && fm.is_finite()
                && let Some(approx) = fp.sub(&fm, prec).div(&two_h, prec)
                && approx.is_finite()
            {
                let err = exact.sub(&approx, prec).abs();
                let scale = Ball::one().add(&exact.abs(), prec);
                let tol = Ball::from_rational(&Rational::from_i64_pair(1, 500).unwrap(), prec)
                    .mul(&scale, prec);
                prop_assert!(
                    err.sub(&tol, prec).is_strictly_negative(),
                    "diff mismatch ({angle:?}) for `{code}` at x={x0}: exact={exact:?}, approx={approx:?}"
                );
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// 256 randomized `polar_slope` cases across both `Radian` and `Degree` modes verified
        /// against 160-bit parametric central difference!
        #[test]
        fn prop_random_polar_slope_matches_parametric_central_diff(
            expr in arb_diff_expr(),
            deg in any::<bool>(),
            t0 in prop_oneof![Just(1i64), Just(2), Just(30), Just(45)],
        ) {
            let angle = if deg { AngleMode::Degree } else { AngleMode::Radian };
            let code = expr.to_code("theta");
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext {
                angle,
                ..EvalContext::default()
            };
            let parsed = parse(&code, &ParseConfig::default());
            let r_expr = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
            let theta = syms.intern("theta");
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;
            let slope = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                let Ok(res) = polar_slope(&mut rcx, r_expr, theta) else {
                    return Ok(());
                };
                res
            };
            assert_polar_slope_matches_parametric(&arena, r_expr, slope, theta, t0, deg);
        }
    }
}
