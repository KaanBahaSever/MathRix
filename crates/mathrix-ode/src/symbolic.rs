//! Pure-MIT exact symbolic ODE solver (`dsolve`) covering:
//! 1. 2nd-order constant-coefficient linear ODEs (`a*y'' + b*y' + c*y = d`) — distinct real,
//!    repeated, and complex-conjugate characteristic roots + IVP (`y(x0)=y0, y'(x0)=v0`).
//! 2. 1st-order linear ODEs (`a(x)*y' + b(x)*y = g(x)`) via integrating factor + IVP (`y(x0)=y0`).
//! 3. 1st-order separable ODEs (`y' = f(x)*g(y)`), including quadrature, power laws `y^n`, and
//!    the logistic equation `y' = r*y*(1 - y/K)` + IVP (`y(x0)=y0`).

use mathrix_ir::{Arena, BuiltinFn, CancelToken, ExprId, Func, Node, RelOp, SymbolId, SymbolTable};
use mathrix_num::{Integer, Rational};

use crate::OdeError;

/// Parsed initial condition `y(x0) = y0` (`order = 0`) or `y'(x0) = v0` (`order = 1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitialCondition {
    /// Derivative order (`0` for `y(x0) = y0`, `1` for `y'(x0) = v0`).
    pub order: u8,
    /// Point `x0` where the condition is evaluated.
    pub x0: ExprId,
    /// Prescribed value `y^(order)(x0)`.
    pub value: ExprId,
}

/// Parses an initial condition expression such as `y(0) = 1` or `y'(0) = 0`.
pub fn parse_initial_condition(
    arena: &Arena,
    syms: &SymbolTable,
    expr: ExprId,
    y_sym: SymbolId,
) -> Result<InitialCondition, OdeError> {
    let Node::Rel(RelOp::Eq, lhs, rhs) = arena.get(expr).clone() else {
        return Err(OdeError::InvalidArgs(
            "initial condition must be an equation like y(0) = 1".to_owned(),
        ));
    };
    let y_name = syms.name(y_sym);
    let y_prime = format!("{y_name}'");
    if let Node::Apply(Func::User(fn_sym), args) = arena.get(lhs).clone()
        && args.len() == 1
    {
        let fname = syms.name(fn_sym);
        if fname == y_name {
            return Ok(InitialCondition {
                order: 0,
                x0: args[0],
                value: rhs,
            });
        }
        if fname == y_prime {
            return Ok(InitialCondition {
                order: 1,
                x0: args[0],
                value: rhs,
            });
        }
    }
    Err(OdeError::InvalidArgs(
        "expected initial condition of the form y(x0) = y0 or y'(x0) = v0".to_owned(),
    ))
}

/// Solves a symbolic ODE `eq` for dependent variable `y_sym` as a function of `x_sym`, applying
/// any provided [`InitialCondition`]s, and returns `y = <closed-form solution>`.
pub fn solve_ode(
    arena: &mut Arena,
    syms: &mut SymbolTable,
    eq: ExprId,
    y_sym: SymbolId,
    x_sym: SymbolId,
    ics: &[InitialCondition],
    cancel: &CancelToken,
) -> Result<ExprId, OdeError> {
    if cancel.is_cancelled() {
        return Err(OdeError::Cancelled);
    }

    let residual = match arena.get(eq).clone() {
        Node::Rel(RelOp::Eq, lhs, rhs) => sub_ir(arena, lhs, rhs)?,
        _ => eq,
    };

    let y_name = syms.name(y_sym).to_owned();
    let y1_name = format!("{y_name}'");
    let y2_name = format!("{y_name}''");

    // 1) Try linear decomposition: c2 * y'' + c1 * y' + c0 * y + free = 0
    if let Some(lin) =
        decompose_linear_ode(arena, syms, residual, y_sym, x_sym, &y1_name, &y2_name)?
    {
        let rhs_free = neg_ir(arena, lin.free)?;
        if let Some(c2) = lin.c2 {
            let sol =
                solve_second_order_const(arena, syms, c2, lin.c1, lin.c0, rhs_free, x_sym, ics)?;
            let y_id = arena.sym(y_sym).map_err(ar_err)?;
            return arena.rel(RelOp::Eq, y_id, sol).map_err(ar_err);
        }
        if let Some(c1) = lin.c1 {
            let sol = solve_first_order_linear(arena, syms, c1, lin.c0, rhs_free, x_sym, ics)?;
            let y_id = arena.sym(y_sym).map_err(ar_err)?;
            return arena.rel(RelOp::Eq, y_id, sol).map_err(ar_err);
        }
    }

    // 2) Try 1st-order separable ODE: y' = f(x) * g(y)
    if let Some(sol) = try_solve_separable(arena, syms, eq, y_sym, x_sym, &y1_name, ics, cancel)? {
        let y_id = arena.sym(y_sym).map_err(ar_err)?;
        return arena.rel(RelOp::Eq, y_id, sol).map_err(ar_err);
    }

    Err(OdeError::Unsupported(
        "could not classify ODE as 1st-order separable/linear or 2nd-order constant-coefficient linear".to_owned(),
    ))
}

struct LinearDecomp {
    c2: Option<ExprId>,
    c1: Option<ExprId>,
    c0: Option<ExprId>,
    free: ExprId,
}

fn ar_err<E: std::fmt::Display>(e: E) -> OdeError {
    OdeError::Arena(e.to_string())
}

fn rat_div(a: &Rational, b: &Rational) -> Result<Rational, OdeError> {
    a.checked_div(b)
        .map_err(|_| OdeError::InvalidArgs("division by zero in ODE".to_owned()))
}

fn add_ir(arena: &mut Arena, a: ExprId, b: ExprId) -> Result<ExprId, OdeError> {
    if is_zero(arena, a) {
        return Ok(b);
    }
    if is_zero(arena, b) {
        return Ok(a);
    }
    if let (Some(ra), Some(rb)) = (as_rat(arena, a), as_rat(arena, b)) {
        return rat_ir(arena, ra + rb);
    }
    arena.add(vec![a, b]).map_err(ar_err)
}

fn sub_ir(arena: &mut Arena, a: ExprId, b: ExprId) -> Result<ExprId, OdeError> {
    let nb = neg_ir(arena, b)?;
    add_ir(arena, a, nb)
}

fn neg_ir(arena: &mut Arena, a: ExprId) -> Result<ExprId, OdeError> {
    if is_zero(arena, a) {
        return Ok(a);
    }
    if let Some(r) = as_rat(arena, a) {
        return rat_ir(arena, -r);
    }
    arena.neg(a).map_err(ar_err)
}

fn mul_ir(arena: &mut Arena, a: ExprId, b: ExprId) -> Result<ExprId, OdeError> {
    if is_zero(arena, a) || is_zero(arena, b) {
        return arena.int(0i64).map_err(ar_err);
    }
    if is_one(arena, a) {
        return Ok(b);
    }
    if is_one(arena, b) {
        return Ok(a);
    }
    if let (Some(ra), Some(rb)) = (as_rat(arena, a), as_rat(arena, b)) {
        return rat_ir(arena, ra * rb);
    }
    arena.mul(vec![a, b]).map_err(ar_err)
}

fn div_ir(arena: &mut Arena, a: ExprId, b: ExprId) -> Result<ExprId, OdeError> {
    if is_zero(arena, b) {
        return Err(OdeError::InvalidArgs(
            "division by zero in ODE evaluation".to_owned(),
        ));
    }
    if is_zero(arena, a) {
        return arena.int(0i64).map_err(ar_err);
    }
    if is_one(arena, b) {
        return Ok(a);
    }
    if let (Some(ra), Some(rb)) = (as_rat(arena, a), as_rat(arena, b)) {
        return rat_ir(arena, rat_div(&ra, &rb)?);
    }
    let neg1 = arena.int(-1i64).map_err(ar_err)?;
    let inv = arena.pow(b, neg1).map_err(ar_err)?;
    mul_ir(arena, a, inv)
}

fn rat_ir(arena: &mut Arena, r: Rational) -> Result<ExprId, OdeError> {
    if r.is_integer() {
        arena.int(r.numer()).map_err(ar_err)
    } else {
        arena.rat(r).map_err(ar_err)
    }
}

fn as_rat(arena: &Arena, id: ExprId) -> Option<Rational> {
    match arena.get(id) {
        Node::Integer(n) => Some(Rational::from_integer(n.clone())),
        Node::Rational(r) => Some(r.clone()),
        Node::Add(xs) => {
            let mut acc = Rational::zero();
            for &x in xs {
                acc = acc + as_rat(arena, x)?;
            }
            Some(acc)
        }
        Node::Mul(xs) => {
            let mut acc = Rational::one();
            for &x in xs {
                acc = acc * as_rat(arena, x)?;
            }
            Some(acc)
        }
        Node::Pow(b, e) => {
            let rb = as_rat(arena, *b)?;
            let re = as_rat(arena, *e)?;
            if !re.is_integer() {
                return None;
            }
            let exp_i64 = re.numer().to_i64()?;
            let exp = i32::try_from(exp_i64).ok()?;
            if exp.unsigned_abs() > 24 {
                return None;
            }
            rb.pow_i32(exp).ok()
        }
        _ => None,
    }
}

fn is_zero(arena: &Arena, id: ExprId) -> bool {
    as_rat(arena, id).is_some_and(|r| r.is_zero())
}

fn is_one(arena: &Arena, id: ExprId) -> bool {
    as_rat(arena, id).is_some_and(|r| r.is_one())
}

fn contains_sym(arena: &Arena, id: ExprId, target: SymbolId) -> bool {
    match arena.get(id) {
        Node::Symbol(s) => *s == target,
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => false,
        Node::Add(xs) | Node::Mul(xs) => xs.iter().any(|&c| contains_sym(arena, c, target)),
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            contains_sym(arena, *a, target) || contains_sym(arena, *b, target)
        }
        Node::Apply(func, args) => {
            matches!(func, Func::User(s) if *s == target)
                || args.iter().any(|&c| contains_sym(arena, c, target))
        }
        Node::Matrix { entries, .. } => entries.iter().any(|&c| contains_sym(arena, c, target)),
    }
}

fn contains_any_y(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
    y_sym: SymbolId,
    y1: &str,
    y2: &str,
) -> bool {
    let y_name = syms.name(y_sym);
    match arena.get(id) {
        Node::Symbol(s) => {
            let n = syms.name(*s);
            *s == y_sym || n == y1 || n == y2
        }
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => false,
        Node::Add(xs) | Node::Mul(xs) => xs
            .iter()
            .any(|&c| contains_any_y(arena, syms, c, y_sym, y1, y2)),
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            contains_any_y(arena, syms, *a, y_sym, y1, y2)
                || contains_any_y(arena, syms, *b, y_sym, y1, y2)
        }
        Node::Apply(func, args) => {
            let hit_fn = match func {
                Func::User(s) => {
                    let n = syms.name(*s);
                    n == y_name || n == y1 || n == y2
                }
                Func::Builtin(_) => false,
            };
            hit_fn
                || args
                    .iter()
                    .any(|&c| contains_any_y(arena, syms, c, y_sym, y1, y2))
        }
        Node::Matrix { entries, .. } => entries
            .iter()
            .any(|&c| contains_any_y(arena, syms, c, y_sym, y1, y2)),
    }
}

fn match_y_deriv(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
    y_sym: SymbolId,
    x_sym: SymbolId,
    y1: &str,
    y2: &str,
) -> Option<u8> {
    let y_name = syms.name(y_sym);
    match arena.get(id) {
        Node::Symbol(s) => {
            let n = syms.name(*s);
            if *s == y_sym {
                Some(0)
            } else if n == y1 {
                Some(1)
            } else if n == y2 {
                Some(2)
            } else {
                None
            }
        }
        Node::Apply(Func::User(s), args) if args.len() == 1 => {
            if matches!(arena.get(args[0]), Node::Symbol(ax) if *ax == x_sym) {
                let n = syms.name(*s);
                if n == y_name {
                    Some(0)
                } else if n == y1 {
                    Some(1)
                } else if n == y2 {
                    Some(2)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Node::Apply(Func::Builtin(BuiltinFn::Diff), args) if args.len() == 2 || args.len() == 3 => {
            let is_y = match_y_deriv(arena, syms, args[0], y_sym, x_sym, y1, y2) == Some(0);
            let is_x = matches!(arena.get(args[1]), Node::Symbol(ax) if *ax == x_sym);
            if !is_y || !is_x {
                return None;
            }
            if args.len() == 2 {
                return Some(1);
            }
            let ord = as_rat(arena, args[2])?;
            if ord == Rational::from(1i64) {
                Some(1)
            } else if ord == Rational::from(2i64) {
                Some(2)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn flatten_add(arena: &Arena, id: ExprId, out: &mut Vec<ExprId>) {
    if let Node::Add(xs) = arena.get(id) {
        for &x in xs {
            flatten_add(arena, x, out);
        }
    } else {
        out.push(id);
    }
}

fn flatten_mul(arena: &Arena, id: ExprId, out: &mut Vec<ExprId>) {
    if let Node::Mul(xs) = arena.get(id) {
        for &x in xs {
            flatten_mul(arena, x, out);
        }
    } else {
        out.push(id);
    }
}

fn decompose_linear_ode(
    arena: &mut Arena,
    syms: &SymbolTable,
    residual: ExprId,
    y_sym: SymbolId,
    x_sym: SymbolId,
    y1: &str,
    y2: &str,
) -> Result<Option<LinearDecomp>, OdeError> {
    let mut terms = Vec::new();
    flatten_add(arena, residual, &mut terms);

    let zero = arena.int(0i64).map_err(ar_err)?;
    let one = arena.int(1i64).map_err(ar_err)?;
    let mut c2 = zero;
    let mut c1 = zero;
    let mut c0 = zero;
    let mut free = zero;

    for term in terms {
        if !contains_any_y(arena, syms, term, y_sym, y1, y2) {
            free = add_ir(arena, free, term)?;
            continue;
        }
        let mut factors = Vec::new();
        flatten_mul(arena, term, &mut factors);
        let mut found_order: Option<u8> = None;
        let mut coeff_factors = Vec::new();
        for f in factors {
            if let Some(ord) = match_y_deriv(arena, syms, f, y_sym, x_sym, y1, y2) {
                if found_order.is_some() {
                    return Ok(None);
                }
                found_order = Some(ord);
            } else if contains_any_y(arena, syms, f, y_sym, y1, y2) {
                return Ok(None);
            } else {
                coeff_factors.push(f);
            }
        }
        let Some(ord) = found_order else {
            return Ok(None);
        };
        let coeff = if coeff_factors.is_empty() {
            one
        } else if coeff_factors.len() == 1 {
            coeff_factors[0]
        } else {
            arena.mul(coeff_factors).map_err(ar_err)?
        };
        match ord {
            0 => c0 = add_ir(arena, c0, coeff)?,
            1 => c1 = add_ir(arena, c1, coeff)?,
            2 => c2 = add_ir(arena, c2, coeff)?,
            _ => return Ok(None),
        }
    }

    Ok(Some(LinearDecomp {
        c2: (!is_zero(arena, c2)).then_some(c2),
        c1: (!is_zero(arena, c1)).then_some(c1),
        c0: (!is_zero(arena, c0)).then_some(c0),
        free,
    }))
}

#[allow(clippy::too_many_arguments)]
fn solve_second_order_const(
    arena: &mut Arena,
    syms: &mut SymbolTable,
    c2: ExprId,
    c1: Option<ExprId>,
    c0: Option<ExprId>,
    rhs_free: ExprId,
    x_sym: SymbolId,
    ics: &[InitialCondition],
) -> Result<ExprId, OdeError> {
    let a = as_rat(arena, c2).ok_or_else(|| {
        OdeError::Unsupported("2nd-order ODE requires constant rational coefficients".to_owned())
    })?;
    let b = match c1 {
        Some(id) => as_rat(arena, id).ok_or_else(|| {
            OdeError::Unsupported(
                "2nd-order ODE requires constant rational coefficients".to_owned(),
            )
        })?,
        None => Rational::zero(),
    };
    let c = match c0 {
        Some(id) => as_rat(arena, id).ok_or_else(|| {
            OdeError::Unsupported(
                "2nd-order ODE requires constant rational coefficients".to_owned(),
            )
        })?,
        None => Rational::zero(),
    };
    let rhs_const = as_rat(arena, rhs_free).ok_or_else(|| {
        OdeError::Unsupported(
            "2nd-order ODE currently supports homogeneous or constant RHS".to_owned(),
        )
    })?;
    let yp_rat = if rhs_const.is_zero() {
        Rational::zero()
    } else if !c.is_zero() {
        rat_div(&rhs_const, &c)?
    } else {
        return Err(OdeError::Unsupported(
            "non-zero constant RHS with c = 0 not yet supported in 2nd-order solver".to_owned(),
        ));
    };

    let ic0_count = ics.iter().filter(|ic| ic.order == 0).count();
    let ic1_count = ics.iter().filter(|ic| ic.order == 1).count();
    if ics.len() > 2 || ic0_count > 1 || ic1_count > 1 || ics.iter().any(|ic| ic.order > 1) {
        return Err(OdeError::InvalidArgs(
            "2nd-order ODE accepts at most one y(x0) and one y'(x0) initial condition".to_owned(),
        ));
    }
    let ic0 = ics.iter().find(|ic| ic.order == 0);
    let ic1 = ics.iter().find(|ic| ic.order == 1);
    let (x0_rat, ivp_pair, partial_y0, partial_v0) = match (ic0, ic1) {
        (Some(i0), Some(i1)) => {
            let x0a = as_rat(arena, i0.x0).ok_or_else(|| {
                OdeError::InvalidArgs("IVP point x0 must be a rational number".to_owned())
            })?;
            let x0b = as_rat(arena, i1.x0).ok_or_else(|| {
                OdeError::InvalidArgs("IVP point x0 must be a rational number".to_owned())
            })?;
            if x0a != x0b {
                return Err(OdeError::Unsupported(
                    "2nd-order IVP requires y(x0) and y'(x0) at the same point x0".to_owned(),
                ));
            }
            let y0 = as_rat(arena, i0.value).ok_or_else(|| {
                OdeError::InvalidArgs("IVP value y(x0) must be a rational number".to_owned())
            })?;
            let v0 = as_rat(arena, i1.value).ok_or_else(|| {
                OdeError::InvalidArgs("IVP value y'(x0) must be a rational number".to_owned())
            })?;
            (x0a, Some((y0 - yp_rat.clone(), v0)), None, None)
        }
        (Some(i0), None) => {
            let x0a = as_rat(arena, i0.x0).ok_or_else(|| {
                OdeError::InvalidArgs("IVP point x0 must be a rational number".to_owned())
            })?;
            let y0 = as_rat(arena, i0.value).ok_or_else(|| {
                OdeError::InvalidArgs("IVP value y(x0) must be a rational number".to_owned())
            })?;
            (x0a, None, Some(y0 - yp_rat.clone()), None)
        }
        (None, Some(i1)) => {
            let x0b = as_rat(arena, i1.x0).ok_or_else(|| {
                OdeError::InvalidArgs("IVP point x0 must be a rational number".to_owned())
            })?;
            let v0 = as_rat(arena, i1.value).ok_or_else(|| {
                OdeError::InvalidArgs("IVP value y'(x0) must be a rational number".to_owned())
            })?;
            (x0b, None, None, Some(v0))
        }
        (None, None) => (Rational::zero(), None, None, None),
    };

    let x_var = arena.sym(x_sym).map_err(ar_err)?;
    let shifted_x = if x0_rat.is_zero() {
        x_var
    } else {
        let x0_ir = rat_ir(arena, x0_rat)?;
        sub_ir(arena, x_var, x0_ir)?
    };

    let c1_sym = syms.intern("C1");
    let c2_sym = syms.intern("C2");
    let c1_var = arena.sym(c1_sym).map_err(ar_err)?;
    let c2_var = arena.sym(c2_sym).map_err(ar_err)?;

    let two = Rational::from(2i64);
    let four = Rational::from(4i64);
    let two_a = two * a.clone();
    let disc = b.clone() * b.clone() - four * a * c;

    let hom = if disc.is_zero() {
        let r = rat_div(&(-b), &two_a)?;
        let (k1, k2) = if let Some((y0h, v0)) = ivp_pair {
            let k1_ir = rat_ir(arena, y0h.clone())?;
            let k2_ir = rat_ir(arena, v0 - r.clone() * y0h)?;
            (k1_ir, k2_ir)
        } else if let Some(y0h) = partial_y0 {
            (rat_ir(arena, y0h)?, c2_var)
        } else if let Some(v0) = partial_v0 {
            let v0_ir = rat_ir(arena, v0)?;
            let r_ir = rat_ir(arena, r.clone())?;
            let r_c1 = mul_ir(arena, r_ir, c1_var)?;
            (c1_var, sub_ir(arena, v0_ir, r_c1)?)
        } else {
            (c1_var, c2_var)
        };
        let lin_part = {
            let t2 = mul_ir(arena, k2, shifted_x)?;
            add_ir(arena, k1, t2)?
        };
        if r.is_zero() {
            lin_part
        } else {
            let r_ir = rat_ir(arena, r)?;
            let rx = mul_ir(arena, r_ir, shifted_x)?;
            let exp_rx = arena
                .apply_builtin(BuiltinFn::Exp, vec![rx])
                .map_err(ar_err)?;
            mul_ir(arena, lin_part, exp_rx)?
        }
    } else if disc > Rational::zero() {
        if let Some(sq) = exact_rational_sqrt(&disc) {
            let r1 = rat_div(&(-b.clone() + sq.clone()), &two_a)?;
            let r2 = rat_div(&(-b - sq), &two_a)?;
            let (k1, k2) = if let Some((y0h, v0)) = ivp_pair {
                let diff = r1.clone() - r2.clone();
                let k1_val = rat_div(&(v0.clone() - r2.clone() * y0h.clone()), &diff)?;
                let k2_val = rat_div(&(r1.clone() * y0h - v0), &diff)?;
                (rat_ir(arena, k1_val)?, rat_ir(arena, k2_val)?)
            } else if let Some(y0h) = partial_y0 {
                let y0_ir = rat_ir(arena, y0h)?;
                (sub_ir(arena, y0_ir, c2_var)?, c2_var)
            } else if let Some(v0) = partial_v0 {
                if r1.is_zero() {
                    let v0_ir = rat_ir(arena, v0)?;
                    let r2_ir = rat_ir(arena, r2.clone())?;
                    (c1_var, div_ir(arena, v0_ir, r2_ir)?)
                } else {
                    let v0_ir = rat_ir(arena, v0)?;
                    let r1_ir = rat_ir(arena, r1.clone())?;
                    let r2_ir = rat_ir(arena, r2.clone())?;
                    let r2_c2 = mul_ir(arena, r2_ir, c2_var)?;
                    let num = sub_ir(arena, v0_ir, r2_c2)?;
                    (div_ir(arena, num, r1_ir)?, c2_var)
                }
            } else {
                (c1_var, c2_var)
            };
            let t1 = exp_scaled_term(arena, k1, r1, shifted_x)?;
            let t2 = exp_scaled_term(arena, k2, r2, shifted_x)?;
            add_ir(arena, t1, t2)?
        } else {
            let disc_ir = rat_ir(arena, disc)?;
            let sq_ir = arena.sqrt(disc_ir).map_err(ar_err)?;
            let neg_b = rat_ir(arena, -b)?;
            let two_a_ir = rat_ir(arena, two_a)?;
            let num1 = add_ir(arena, neg_b, sq_ir)?;
            let num2 = sub_ir(arena, neg_b, sq_ir)?;
            let r1_ir = div_ir(arena, num1, two_a_ir)?;
            let r2_ir = div_ir(arena, num2, two_a_ir)?;
            let (k1, k2) = if let Some((y0h, v0)) = ivp_pair {
                let y0_ir = rat_ir(arena, y0h)?;
                let v0_ir = rat_ir(arena, v0)?;
                let diff = sub_ir(arena, r1_ir, r2_ir)?;
                let r2y0 = mul_ir(arena, r2_ir, y0_ir)?;
                let r1y0 = mul_ir(arena, r1_ir, y0_ir)?;
                let k1_num = sub_ir(arena, v0_ir, r2y0)?;
                let k2_num = sub_ir(arena, r1y0, v0_ir)?;
                (div_ir(arena, k1_num, diff)?, div_ir(arena, k2_num, diff)?)
            } else if let Some(y0h) = partial_y0 {
                let y0_ir = rat_ir(arena, y0h)?;
                (sub_ir(arena, y0_ir, c2_var)?, c2_var)
            } else if let Some(v0) = partial_v0 {
                let v0_ir = rat_ir(arena, v0)?;
                let r2_c2 = mul_ir(arena, r2_ir, c2_var)?;
                let num = sub_ir(arena, v0_ir, r2_c2)?;
                (div_ir(arena, num, r1_ir)?, c2_var)
            } else {
                (c1_var, c2_var)
            };
            let e1_arg = mul_ir(arena, r1_ir, shifted_x)?;
            let e2_arg = mul_ir(arena, r2_ir, shifted_x)?;
            let e1 = arena
                .apply_builtin(BuiltinFn::Exp, vec![e1_arg])
                .map_err(ar_err)?;
            let e2 = arena
                .apply_builtin(BuiltinFn::Exp, vec![e2_arg])
                .map_err(ar_err)?;
            let t1 = mul_ir(arena, k1, e1)?;
            let t2 = mul_ir(arena, k2, e2)?;
            add_ir(arena, t1, t2)?
        }
    } else {
        let alpha = rat_div(&(-b), &two_a)?;
        let two_a_sq = two_a.clone() * two_a;
        let beta_sq = rat_div(&(-disc), &two_a_sq)?;
        let beta_ir = if let Some(b_rat) = exact_rational_sqrt(&beta_sq) {
            rat_ir(arena, b_rat)?
        } else {
            let bsq_ir = rat_ir(arena, beta_sq)?;
            arena.sqrt(bsq_ir).map_err(ar_err)?
        };
        let (k1, k2) = if let Some((y0h, v0)) = ivp_pair {
            let k1_ir = rat_ir(arena, y0h.clone())?;
            let k2_num = rat_ir(arena, v0 - alpha.clone() * y0h)?;
            let k2_ir = div_ir(arena, k2_num, beta_ir)?;
            (k1_ir, k2_ir)
        } else if let Some(y0h) = partial_y0 {
            (rat_ir(arena, y0h)?, c2_var)
        } else if let Some(v0) = partial_v0 {
            let v0_ir = rat_ir(arena, v0)?;
            let a_ir = rat_ir(arena, alpha.clone())?;
            let a_c1 = mul_ir(arena, a_ir, c1_var)?;
            let num = sub_ir(arena, v0_ir, a_c1)?;
            (c1_var, div_ir(arena, num, beta_ir)?)
        } else {
            (c1_var, c2_var)
        };
        let bx = mul_ir(arena, beta_ir, shifted_x)?;
        let cos_bx = arena
            .apply_builtin(BuiltinFn::Cos, vec![bx])
            .map_err(ar_err)?;
        let sin_bx = arena
            .apply_builtin(BuiltinFn::Sin, vec![bx])
            .map_err(ar_err)?;
        let t1 = mul_ir(arena, k1, cos_bx)?;
        let t2 = mul_ir(arena, k2, sin_bx)?;
        let trig = add_ir(arena, t1, t2)?;
        if alpha.is_zero() {
            trig
        } else {
            let a_ir = rat_ir(arena, alpha)?;
            let ax = mul_ir(arena, a_ir, shifted_x)?;
            let exp_ax = arena
                .apply_builtin(BuiltinFn::Exp, vec![ax])
                .map_err(ar_err)?;
            mul_ir(arena, exp_ax, trig)?
        }
    };

    if yp_rat.is_zero() {
        Ok(hom)
    } else {
        let yp_ir = rat_ir(arena, yp_rat)?;
        add_ir(arena, hom, yp_ir)
    }
}

fn exp_scaled_term(
    arena: &mut Arena,
    coeff: ExprId,
    r: Rational,
    x: ExprId,
) -> Result<ExprId, OdeError> {
    if is_zero(arena, coeff) {
        return arena.int(0i64).map_err(ar_err);
    }
    if r.is_zero() {
        return Ok(coeff);
    }
    let r_ir = rat_ir(arena, r)?;
    let rx = mul_ir(arena, r_ir, x)?;
    let exp_rx = arena
        .apply_builtin(BuiltinFn::Exp, vec![rx])
        .map_err(ar_err)?;
    mul_ir(arena, coeff, exp_rx)
}

fn solve_first_order_linear(
    arena: &mut Arena,
    syms: &mut SymbolTable,
    c1: ExprId,
    c0: Option<ExprId>,
    rhs_free: ExprId,
    x_sym: SymbolId,
    ics: &[InitialCondition],
) -> Result<ExprId, OdeError> {
    if ics.len() > 1 || ics.iter().any(|ic| ic.order != 0) {
        return Err(OdeError::InvalidArgs(
            "1st-order ODE accepts at most one y(x0) = y0 initial condition".to_owned(),
        ));
    }
    let p_expr = match c0 {
        Some(c0_id) => div_ir(arena, c0_id, c1)?,
        None => arena.int(0i64).map_err(ar_err)?,
    };
    let q_expr = div_ir(arena, rhs_free, c1)?;

    let c1_sym = syms.intern("C1");
    let c1_var = arena.sym(c1_sym).map_err(ar_err)?;

    if is_zero(arena, p_expr) {
        let antideriv = integrate_elementary(arena, q_expr, x_sym)?;
        if let Some(ic) = ics.first() {
            let f_x0 = subst_sym(arena, antideriv, x_sym, ic.x0)?;
            let k = sub_ir(arena, ic.value, f_x0)?;
            return add_ir(arena, antideriv, k);
        }
        return add_ir(arena, antideriv, c1_var);
    }

    if is_zero(arena, q_expr) {
        let neg_p = neg_ir(arena, p_expr)?;
        let int_neg_p = integrate_elementary(arena, neg_p, x_sym)?;
        let hom_basis = simplify_exp_of(arena, int_neg_p)?;
        if let Some(ic) = ics.first() {
            let basis_x0 = subst_sym(arena, hom_basis, x_sym, ic.x0)?;
            if is_zero(arena, basis_x0) {
                // Singular IVP point (e.g. `x*y' = y, y(0) = 0` has non-unique family `C1 * x`,
                // whereas `y(0) = 1` has no solution!).
                if is_zero(arena, ic.value) {
                    return mul_ir(arena, c1_var, hom_basis);
                }
                return Err(OdeError::InvalidArgs(
                    "initial condition incompatible at singular point of ODE".to_owned(),
                ));
            }
            let k = div_ir(arena, ic.value, basis_x0)?;
            return mul_ir(arena, k, hom_basis);
        }
        return mul_ir(arena, c1_var, hom_basis);
    }

    let int_p = integrate_elementary(arena, p_expr, x_sym)?;
    let mu = simplify_exp_of(arena, int_p)?;
    let neg_int_p = neg_ir(arena, int_p)?;
    let inv_mu = simplify_exp_of(arena, neg_int_p)?;

    let mu_q = mul_ir(arena, mu, q_expr)?;
    let int_mu_q = integrate_mu_q(arena, mu_q, x_sym)?;
    let yp = simplify_inv_mu_times(arena, inv_mu, int_mu_q, int_p)?;

    if let Some(ic) = ics.first() {
        let yp_x0 = subst_sym(arena, yp, x_sym, ic.x0)?;
        let basis_x0 = subst_sym(arena, inv_mu, x_sym, ic.x0)?;
        let diff = sub_ir(arena, ic.value, yp_x0)?;
        if is_zero(arena, basis_x0) {
            if is_zero(arena, diff) {
                let hom = mul_ir(arena, c1_var, inv_mu)?;
                return add_ir(arena, yp, hom);
            }
            return Err(OdeError::InvalidArgs(
                "initial condition incompatible at singular point of ODE".to_owned(),
            ));
        }
        let k = div_ir(arena, diff, basis_x0)?;
        let hom = mul_ir(arena, k, inv_mu)?;
        return add_ir(arena, yp, hom);
    }

    let hom = mul_ir(arena, c1_var, inv_mu)?;
    add_ir(arena, yp, hom)
}

#[allow(clippy::too_many_arguments)]
fn try_solve_separable(
    arena: &mut Arena,
    syms: &mut SymbolTable,
    eq: ExprId,
    y_sym: SymbolId,
    x_sym: SymbolId,
    y1: &str,
    ics: &[InitialCondition],
    cancel: &CancelToken,
) -> Result<Option<ExprId>, OdeError> {
    if cancel.is_cancelled() {
        return Err(OdeError::Cancelled);
    }
    let y2 = format!("{y1}'");
    let Node::Rel(RelOp::Eq, lhs, rhs) = arena.get(eq).clone() else {
        return Ok(None);
    };
    let rhs_expr = if match_y_deriv(arena, syms, lhs, y_sym, x_sym, y1, &y2) == Some(1) {
        rhs
    } else if match_y_deriv(arena, syms, rhs, y_sym, x_sym, y1, &y2) == Some(1) {
        lhs
    } else {
        return Ok(None);
    };
    if contains_sym_name(arena, syms, rhs_expr, y1) || contains_sym_name(arena, syms, rhs_expr, &y2)
    {
        return Ok(None);
    }

    let mut factors = Vec::new();
    flatten_mul(arena, rhs_expr, &mut factors);
    let one = arena.int(1i64).map_err(ar_err)?;
    let mut fx_factors = Vec::new();
    let mut gy_factors = Vec::new();
    for f in factors {
        let has_x = contains_sym(arena, f, x_sym);
        let has_y = contains_sym(arena, f, y_sym);
        if has_x && has_y {
            return Ok(None);
        }
        if has_y {
            gy_factors.push(f);
        } else {
            fx_factors.push(f);
        }
    }
    let fx = if fx_factors.is_empty() {
        one
    } else if fx_factors.len() == 1 {
        fx_factors[0]
    } else {
        arena.mul(fx_factors).map_err(ar_err)?
    };
    let gy = if gy_factors.is_empty() {
        one
    } else if gy_factors.len() == 1 {
        gy_factors[0]
    } else {
        arena.mul(gy_factors).map_err(ar_err)?
    };

    if ics.len() > 1 || ics.iter().any(|ic| ic.order != 0) {
        return Err(OdeError::InvalidArgs(
            "1st-order separable ODE accepts at most one y(x0) = y0 initial condition".to_owned(),
        ));
    }
    // Check constant equilibrium IVP (`g(y0) == 0` -> exact constant solution `y(x) = y0`!).
    // Handles e.g. `y' = y^2, y(0) = 0` and `y' = y*(1 - y), y(0) = 0` cleanly without dividing by 0!
    if let Some(ic) = ics.first() {
        let gy0 = subst_sym(arena, gy, y_sym, ic.value)?;
        if is_zero(arena, gy0) {
            return Ok(Some(ic.value));
        }
    }

    let big_f = integrate_elementary(arena, fx, x_sym)?;
    let c1_sym = syms.intern("C1");
    let c1_var = arena.sym(c1_sym).map_err(ar_err)?;

    if let Some(p) = match_var_power(arena, gy, y_sym) {
        if p == Rational::one() {
            let exp_f = simplify_exp_of(arena, big_f)?;
            if let Some(ic) = ics.iter().find(|i| i.order == 0) {
                let b0 = subst_sym(arena, exp_f, x_sym, ic.x0)?;
                let k = div_ir(arena, ic.value, b0)?;
                return Ok(Some(mul_ir(arena, k, exp_f)?));
            }
            return Ok(Some(mul_ir(arena, c1_var, exp_f)?));
        }
        let one_minus_p = Rational::one() - p;
        let omp_ir = rat_ir(arena, one_minus_p.clone())?;
        let inv_omp = rat_div(&Rational::one(), &one_minus_p)?;
        let inv_omp_ir = rat_ir(arena, inv_omp)?;

        let inner = if let Some(ic) = ics.iter().find(|i| i.order == 0) {
            let y0_pow = arena.pow(ic.value, omp_ir).map_err(ar_err)?;
            let f_x0 = subst_sym(arena, big_f, x_sym, ic.x0)?;
            let scaled_f_x0 = mul_ir(arena, omp_ir, f_x0)?;
            let k = sub_ir(arena, y0_pow, scaled_f_x0)?;
            let scaled_f = mul_ir(arena, omp_ir, big_f)?;
            add_ir(arena, scaled_f, k)?
        } else {
            let scaled_f = mul_ir(arena, omp_ir, big_f)?;
            add_ir(arena, scaled_f, c1_var)?
        };
        let sol = arena.pow(inner, inv_omp_ir).map_err(ar_err)?;
        return Ok(Some(sol));
    }

    if let Some((a_coeff, b_coeff)) = match_logistic_gy(arena, gy, y_sym)? {
        let neg_a = neg_ir(arena, a_coeff)?;
        let neg_af = mul_ir(arena, neg_a, big_f)?;
        let exp_neg_af = arena
            .apply_builtin(BuiltinFn::Exp, vec![neg_af])
            .map_err(ar_err)?;
        let k_term = if let Some(ic) = ics.iter().find(|i| i.order == 0) {
            let a_div_y0 = div_ir(arena, a_coeff, ic.value)?;
            let diff = sub_ir(arena, a_div_y0, b_coeff)?;
            let f_x0 = subst_sym(arena, big_f, x_sym, ic.x0)?;
            let af_x0 = mul_ir(arena, a_coeff, f_x0)?;
            let exp_pos = arena
                .apply_builtin(BuiltinFn::Exp, vec![af_x0])
                .map_err(ar_err)?;
            mul_ir(arena, diff, exp_pos)?
        } else {
            c1_var
        };
        let ke = mul_ir(arena, k_term, exp_neg_af)?;
        let denom = add_ir(arena, b_coeff, ke)?;
        let sol = div_ir(arena, a_coeff, denom)?;
        return Ok(Some(sol));
    }

    Ok(None)
}

fn contains_sym_name(arena: &Arena, syms: &SymbolTable, id: ExprId, target: &str) -> bool {
    match arena.get(id) {
        Node::Symbol(s) => syms.name(*s) == target,
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => false,
        Node::Add(xs) | Node::Mul(xs) => xs
            .iter()
            .any(|&c| contains_sym_name(arena, syms, c, target)),
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            contains_sym_name(arena, syms, *a, target) || contains_sym_name(arena, syms, *b, target)
        }
        Node::Apply(func, args) => {
            matches!(func, Func::User(s) if syms.name(*s) == target)
                || args
                    .iter()
                    .any(|&c| contains_sym_name(arena, syms, c, target))
        }
        Node::Matrix { entries, .. } => entries
            .iter()
            .any(|&c| contains_sym_name(arena, syms, c, target)),
    }
}

fn match_logistic_gy(
    arena: &mut Arena,
    gy: ExprId,
    y_sym: SymbolId,
) -> Result<Option<(ExprId, ExprId)>, OdeError> {
    let mut factors = Vec::new();
    flatten_mul(arena, gy, &mut factors);
    let mut has_plain_y = false;
    let mut rest = Vec::new();
    for f in factors {
        if !has_plain_y && matches!(arena.get(f), Node::Symbol(s) if *s == y_sym) {
            has_plain_y = true;
        } else {
            rest.push(f);
        }
    }
    if !has_plain_y || rest.len() != 1 {
        return Ok(None);
    }
    let linear_factor = rest[0];
    let mut terms = Vec::new();
    flatten_add(arena, linear_factor, &mut terms);
    let zero = arena.int(0i64).map_err(ar_err)?;
    let one = arena.int(1i64).map_err(ar_err)?;
    let mut a_const = zero;
    let mut c_lin = zero;
    for t in terms {
        if contains_sym(arena, t, y_sym) {
            let mut tf = Vec::new();
            flatten_mul(arena, t, &mut tf);
            let mut found_y = false;
            let mut cf = Vec::new();
            for item in tf {
                if !found_y && matches!(arena.get(item), Node::Symbol(s) if *s == y_sym) {
                    found_y = true;
                } else if contains_sym(arena, item, y_sym) {
                    return Ok(None);
                } else {
                    cf.push(item);
                }
            }
            if !found_y {
                return Ok(None);
            }
            let c_part = if cf.is_empty() {
                one
            } else if cf.len() == 1 {
                cf[0]
            } else {
                arena.mul(cf).map_err(ar_err)?
            };
            c_lin = add_ir(arena, c_lin, c_part)?;
        } else {
            a_const = add_ir(arena, a_const, t)?;
        }
    }
    if is_zero(arena, a_const) || is_zero(arena, c_lin) {
        return Ok(None);
    }
    let b_pos = neg_ir(arena, c_lin)?;
    Ok(Some((a_const, b_pos)))
}

fn match_var_power(arena: &Arena, id: ExprId, var: SymbolId) -> Option<Rational> {
    match arena.get(id) {
        Node::Symbol(s) if *s == var => Some(Rational::one()),
        Node::Pow(base, exp) if matches!(arena.get(*base), Node::Symbol(s) if *s == var) => {
            as_rat(arena, *exp)
        }
        _ => None,
    }
}

fn integrate_elementary(
    arena: &mut Arena,
    expr: ExprId,
    x_sym: SymbolId,
) -> Result<ExprId, OdeError> {
    if !contains_sym(arena, expr, x_sym) {
        let x = arena.sym(x_sym).map_err(ar_err)?;
        return mul_ir(arena, expr, x);
    }

    if let Node::Add(xs) = arena.get(expr).clone() {
        let mut out = arena.int(0i64).map_err(ar_err)?;
        for t in xs {
            let it = integrate_elementary(arena, t, x_sym)?;
            out = add_ir(arena, out, it)?;
        }
        return Ok(out);
    }

    let mut factors = Vec::new();
    flatten_mul(arena, expr, &mut factors);
    let one = arena.int(1i64).map_err(ar_err)?;
    let mut const_factors = Vec::new();
    let mut x_factors = Vec::new();
    for f in factors {
        if contains_sym(arena, f, x_sym) {
            x_factors.push(f);
        } else {
            const_factors.push(f);
        }
    }
    let c_prod = if const_factors.is_empty() {
        one
    } else if const_factors.len() == 1 {
        const_factors[0]
    } else {
        arena.mul(const_factors).map_err(ar_err)?
    };

    let mut x_power = Rational::zero();
    let mut exp_lin: Option<ExprId> = None;
    let mut other: Vec<ExprId> = Vec::new();
    for xf in x_factors {
        if let Some(p) = match_var_power(arena, xf, x_sym) {
            x_power = x_power + p;
        } else if let Some(a) = match_exp_linear(arena, xf, x_sym)? {
            exp_lin = match exp_lin {
                None => Some(a),
                Some(prev) => Some(add_ir(arena, prev, a)?),
            };
        } else {
            other.push(xf);
        }
    }

    if exp_lin.is_none() && other.is_empty() {
        let x = arena.sym(x_sym).map_err(ar_err)?;
        if x_power == Rational::from(-1i64) {
            let ln_x = arena
                .apply_builtin(BuiltinFn::Ln, vec![x])
                .map_err(ar_err)?;
            return mul_ir(arena, c_prod, ln_x);
        }
        let next_p = x_power + Rational::one();
        let next_p_ir = rat_ir(arena, next_p.clone())?;
        let x_pow = if next_p == Rational::one() {
            x
        } else {
            arena.pow(x, next_p_ir).map_err(ar_err)?
        };
        let coeff = div_ir(arena, c_prod, next_p_ir)?;
        return mul_ir(arena, coeff, x_pow);
    }

    if let Some(a) = exp_lin
        && other.is_empty()
    {
        if is_zero(arena, a) {
            let x_only = if x_power.is_zero() {
                c_prod
            } else {
                let x = arena.sym(x_sym).map_err(ar_err)?;
                let p_ir = rat_ir(arena, x_power)?;
                let xp = arena.pow(x, p_ir).map_err(ar_err)?;
                mul_ir(arena, c_prod, xp)?
            };
            return integrate_elementary(arena, x_only, x_sym);
        }
        let x = arena.sym(x_sym).map_err(ar_err)?;
        let ax = mul_ir(arena, a, x)?;
        let exp_ax = arena
            .apply_builtin(BuiltinFn::Exp, vec![ax])
            .map_err(ar_err)?;
        if x_power.is_zero() {
            let coeff = div_ir(arena, c_prod, a)?;
            return mul_ir(arena, coeff, exp_ax);
        }
        if x_power == Rational::one() {
            let t1 = div_ir(arena, x, a)?;
            let a2 = mul_ir(arena, a, a)?;
            let t2 = div_ir(arena, one, a2)?;
            let bracket = sub_ir(arena, t1, t2)?;
            let body = mul_ir(arena, bracket, exp_ax)?;
            return mul_ir(arena, c_prod, body);
        }
        if x_power == Rational::from(2i64) {
            let two = arena.int(2i64).map_err(ar_err)?;
            let x2 = arena.pow(x, two).map_err(ar_err)?;
            let a2 = mul_ir(arena, a, a)?;
            let a3 = mul_ir(arena, a2, a)?;
            let t1 = div_ir(arena, x2, a)?;
            let two_x = mul_ir(arena, two, x)?;
            let t2 = div_ir(arena, two_x, a2)?;
            let t3 = div_ir(arena, two, a3)?;
            let b1 = sub_ir(arena, t1, t2)?;
            let b2 = add_ir(arena, b1, t3)?;
            let body = mul_ir(arena, b2, exp_ax)?;
            return mul_ir(arena, c_prod, body);
        }
    }

    if x_power.is_zero()
        && exp_lin.is_none()
        && other.len() == 1
        && let Node::Apply(Func::Builtin(func), args) = arena.get(other[0]).clone()
        && args.len() == 1
        && let Some(a) = match_linear_coeff(arena, args[0], x_sym)?
    {
        match func {
            BuiltinFn::Sin => {
                let cos_u = arena
                    .apply_builtin(BuiltinFn::Cos, vec![args[0]])
                    .map_err(ar_err)?;
                let neg_c = neg_ir(arena, c_prod)?;
                let coeff = div_ir(arena, neg_c, a)?;
                return mul_ir(arena, coeff, cos_u);
            }
            BuiltinFn::Cos => {
                let sin_u = arena
                    .apply_builtin(BuiltinFn::Sin, vec![args[0]])
                    .map_err(ar_err)?;
                let coeff = div_ir(arena, c_prod, a)?;
                return mul_ir(arena, coeff, sin_u);
            }
            _ => {}
        }
    }

    if x_power.is_zero()
        && let Some(k) = exp_lin
        && other.len() == 1
        && let Node::Apply(Func::Builtin(func), args) = arena.get(other[0]).clone()
        && args.len() == 1
        && matches!(func, BuiltinFn::Sin | BuiltinFn::Cos)
        && let Some(b) = match_linear_coeff(arena, args[0], x_sym)?
    {
        let x = arena.sym(x_sym).map_err(ar_err)?;
        let kx = mul_ir(arena, k, x)?;
        let exp_kx = arena
            .apply_builtin(BuiltinFn::Exp, vec![kx])
            .map_err(ar_err)?;
        let sin_u = arena
            .apply_builtin(BuiltinFn::Sin, vec![args[0]])
            .map_err(ar_err)?;
        let cos_u = arena
            .apply_builtin(BuiltinFn::Cos, vec![args[0]])
            .map_err(ar_err)?;
        let k2 = mul_ir(arena, k, k)?;
        let b2 = mul_ir(arena, b, b)?;
        let denom = add_ir(arena, k2, b2)?;
        let num = match func {
            BuiltinFn::Sin => {
                let t1 = mul_ir(arena, k, sin_u)?;
                let t2 = mul_ir(arena, b, cos_u)?;
                sub_ir(arena, t1, t2)?
            }
            BuiltinFn::Cos => {
                let t1 = mul_ir(arena, k, cos_u)?;
                let t2 = mul_ir(arena, b, sin_u)?;
                add_ir(arena, t1, t2)?
            }
            _ => unreachable!(),
        };
        let coeff = div_ir(arena, c_prod, denom)?;
        let scaled = mul_ir(arena, coeff, exp_kx)?;
        return mul_ir(arena, scaled, num);
    }

    if x_power == Rational::one()
        && exp_lin.is_none()
        && other.len() == 1
        && let Node::Apply(Func::Builtin(BuiltinFn::Exp), args) = arena.get(other[0]).clone()
        && args.len() == 1
        && let Some(c_quad) = match_quad_coeff(arena, args[0], x_sym)?
    {
        let two = arena.int(2i64).map_err(ar_err)?;
        let two_c = mul_ir(arena, two, c_quad)?;
        let coeff = div_ir(arena, c_prod, two_c)?;
        return mul_ir(arena, coeff, other[0]);
    }

    Err(OdeError::Unsupported(
        "integrand in ODE does not match elementary symbolic form".to_owned(),
    ))
}

fn integrate_mu_q(arena: &mut Arena, mu_q: ExprId, x_sym: SymbolId) -> Result<ExprId, OdeError> {
    let expanded = distribute_mul_over_add(arena, mu_q)?;
    integrate_elementary(arena, expanded, x_sym)
}

fn distribute_mul_over_add(arena: &mut Arena, expr: ExprId) -> Result<ExprId, OdeError> {
    let Node::Mul(xs) = arena.get(expr).clone() else {
        return Ok(expr);
    };
    let mut sum_idx = None;
    for (i, &f) in xs.iter().enumerate() {
        if matches!(arena.get(f), Node::Add(_)) {
            sum_idx = Some(i);
            break;
        }
    }
    let Some(idx) = sum_idx else {
        return Ok(expr);
    };
    let Node::Add(terms) = arena.get(xs[idx]).clone() else {
        return Ok(expr);
    };
    let mut acc = arena.int(0i64).map_err(ar_err)?;
    for t in terms {
        let mut factors = xs.to_vec();
        factors[idx] = t;
        let prod = arena.mul(factors).map_err(ar_err)?;
        let dist = distribute_mul_over_add(arena, prod)?;
        acc = add_ir(arena, acc, dist)?;
    }
    Ok(acc)
}

fn simplify_exp_of(arena: &mut Arena, arg: ExprId) -> Result<ExprId, OdeError> {
    if is_zero(arena, arg) {
        return arena.int(1i64).map_err(ar_err);
    }
    let mut factors = Vec::new();
    flatten_mul(arena, arg, &mut factors);
    let mut ln_arg: Option<ExprId> = None;
    let mut rest = Vec::new();
    for f in factors {
        if ln_arg.is_none()
            && let Node::Apply(Func::Builtin(BuiltinFn::Ln), args) = arena.get(f).clone()
            && args.len() == 1
        {
            ln_arg = Some(args[0]);
        } else {
            rest.push(f);
        }
    }
    if let Some(u) = ln_arg {
        if rest.is_empty() {
            return Ok(u);
        }
        let exp = if rest.len() == 1 {
            rest[0]
        } else {
            arena.mul(rest).map_err(ar_err)?
        };
        if is_one(arena, exp) {
            return Ok(u);
        }
        return arena.pow(u, exp).map_err(ar_err);
    }
    arena
        .apply_builtin(BuiltinFn::Exp, vec![arg])
        .map_err(ar_err)
}

fn simplify_inv_mu_times(
    arena: &mut Arena,
    inv_mu: ExprId,
    int_mu_q: ExprId,
    int_p: ExprId,
) -> Result<ExprId, OdeError> {
    let mut terms = Vec::new();
    flatten_add(arena, int_mu_q, &mut terms);
    let mut acc = arena.int(0i64).map_err(ar_err)?;
    for t in terms {
        let mut factors = Vec::new();
        flatten_mul(arena, t, &mut factors);
        let mut cancelled = false;
        let mut kept = Vec::new();
        for f in factors {
            if !cancelled
                && let Node::Apply(Func::Builtin(BuiltinFn::Exp), args) = arena.get(f).clone()
                && args.len() == 1
                && args[0] == int_p
            {
                cancelled = true;
            } else {
                kept.push(f);
            }
        }
        let piece = if cancelled {
            if kept.is_empty() {
                arena.int(1i64).map_err(ar_err)?
            } else if kept.len() == 1 {
                kept[0]
            } else {
                arena.mul(kept).map_err(ar_err)?
            }
        } else {
            mul_ir(arena, inv_mu, t)?
        };
        acc = add_ir(arena, acc, piece)?;
    }
    Ok(acc)
}

fn match_exp_linear(
    arena: &mut Arena,
    id: ExprId,
    x_sym: SymbolId,
) -> Result<Option<ExprId>, OdeError> {
    if let Node::Apply(Func::Builtin(BuiltinFn::Exp), args) = arena.get(id).clone()
        && args.len() == 1
    {
        return match_linear_coeff(arena, args[0], x_sym);
    }
    Ok(None)
}

fn match_linear_coeff(
    arena: &mut Arena,
    id: ExprId,
    x_sym: SymbolId,
) -> Result<Option<ExprId>, OdeError> {
    if matches!(arena.get(id), Node::Symbol(s) if *s == x_sym) {
        return Ok(Some(arena.int(1i64).map_err(ar_err)?));
    }
    let mut factors = Vec::new();
    flatten_mul(arena, id, &mut factors);
    let mut found_x = false;
    let mut rest = Vec::new();
    for f in factors {
        if !found_x && matches!(arena.get(f), Node::Symbol(s) if *s == x_sym) {
            found_x = true;
        } else if contains_sym(arena, f, x_sym) {
            return Ok(None);
        } else {
            rest.push(f);
        }
    }
    if !found_x {
        return Ok(None);
    }
    if rest.is_empty() {
        Ok(Some(arena.int(1i64).map_err(ar_err)?))
    } else if rest.len() == 1 {
        Ok(Some(rest[0]))
    } else {
        Ok(Some(arena.mul(rest).map_err(ar_err)?))
    }
}

fn match_quad_coeff(
    arena: &mut Arena,
    id: ExprId,
    x_sym: SymbolId,
) -> Result<Option<ExprId>, OdeError> {
    if match_var_power(arena, id, x_sym) == Some(Rational::from(2i64)) {
        return Ok(Some(arena.int(1i64).map_err(ar_err)?));
    }
    let mut factors = Vec::new();
    flatten_mul(arena, id, &mut factors);
    let mut found_x2 = false;
    let mut rest = Vec::new();
    for f in factors {
        if !found_x2 && match_var_power(arena, f, x_sym) == Some(Rational::from(2i64)) {
            found_x2 = true;
        } else if contains_sym(arena, f, x_sym) {
            return Ok(None);
        } else {
            rest.push(f);
        }
    }
    if !found_x2 {
        return Ok(None);
    }
    if rest.is_empty() {
        Ok(Some(arena.int(1i64).map_err(ar_err)?))
    } else if rest.len() == 1 {
        Ok(Some(rest[0]))
    } else {
        Ok(Some(arena.mul(rest).map_err(ar_err)?))
    }
}

fn subst_sym(
    arena: &mut Arena,
    id: ExprId,
    var: SymbolId,
    val: ExprId,
) -> Result<ExprId, OdeError> {
    match arena.get(id).clone() {
        Node::Symbol(s) if s == var => Ok(val),
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(id),
        Node::Add(xs) => {
            let mut acc = arena.int(0i64).map_err(ar_err)?;
            for x in xs {
                let sx = subst_sym(arena, x, var, val)?;
                acc = add_ir(arena, acc, sx)?;
            }
            Ok(acc)
        }
        Node::Mul(xs) => {
            let mut acc = arena.int(1i64).map_err(ar_err)?;
            for x in xs {
                let sx = subst_sym(arena, x, var, val)?;
                acc = mul_ir(arena, acc, sx)?;
            }
            Ok(acc)
        }
        Node::Pow(b, e) => {
            let sb = subst_sym(arena, b, var, val)?;
            let se = subst_sym(arena, e, var, val)?;
            if is_zero(arena, se) {
                return arena.int(1i64).map_err(ar_err);
            }
            if is_one(arena, se) {
                return Ok(sb);
            }
            if let (Some(rb), Some(re)) = (as_rat(arena, sb), as_rat(arena, se))
                && re.is_integer()
                && let Some(exp_i64) = re.numer().to_i64()
                && let Ok(exp_i32) = i32::try_from(exp_i64)
                && exp_i32.unsigned_abs() <= 16
            {
                let res = rb
                    .pow_i32(exp_i32)
                    .map_err(|_| OdeError::InvalidArgs("0 to negative power in IVP".to_owned()))?;
                return rat_ir(arena, res);
            }
            arena.pow(sb, se).map_err(ar_err)
        }
        Node::Apply(Func::Builtin(func), args) => {
            let mut out = Vec::with_capacity(args.len());
            for a in args {
                out.push(subst_sym(arena, a, var, val)?);
            }
            if out.len() == 1 {
                match func {
                    BuiltinFn::Exp | BuiltinFn::Cos if is_zero(arena, out[0]) => {
                        return arena.int(1i64).map_err(ar_err);
                    }
                    BuiltinFn::Sin if is_zero(arena, out[0]) => {
                        return arena.int(0i64).map_err(ar_err);
                    }
                    BuiltinFn::Ln if is_one(arena, out[0]) => {
                        return arena.int(0i64).map_err(ar_err);
                    }
                    _ => {}
                }
            }
            arena.apply_builtin(func, out).map_err(ar_err)
        }
        Node::Apply(Func::User(u), args) => {
            let mut out = Vec::with_capacity(args.len());
            for a in args {
                out.push(subst_sym(arena, a, var, val)?);
            }
            arena.apply_user(u, out).map_err(ar_err)
        }
        Node::Rel(op, l, r) => {
            let sl = subst_sym(arena, l, var, val)?;
            let sr = subst_sym(arena, r, var, val)?;
            arena.rel(op, sl, sr).map_err(ar_err)
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for e in entries {
                out.push(subst_sym(arena, e, var, val)?);
            }
            arena.matrix(rows, cols, out).map_err(ar_err)
        }
    }
}

fn exact_rational_sqrt(r: &Rational) -> Option<Rational> {
    if *r < Rational::zero() {
        return None;
    }
    if r.is_zero() {
        return Some(Rational::zero());
    }
    let n_sq = exact_int_sqrt(&r.numer())?;
    let d_sq = exact_int_sqrt(&r.denom())?;
    Rational::new(n_sq, d_sq).ok()
}

fn exact_int_sqrt(n: &Integer) -> Option<Integer> {
    if *n < Integer::zero() {
        return None;
    }
    let val = n.to_u64()?;
    let root = isqrt_u64(val);
    if root.checked_mul(root) == Some(val) {
        Some(Integer::from(root))
    } else {
        None
    }
}

fn isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = 1u64 << ((64 - n.leading_zeros()).div_ceil(2));
    loop {
        let next = u64::midpoint(x, n / x);
        if next >= x {
            return x;
        }
        x = next;
    }
}
