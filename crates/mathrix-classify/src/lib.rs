#![forbid(unsafe_code)]

//! Sub-millisecond deterministic [`SurfaceAst`] classifier and contextual smart-chip generator
//! (ADR-0009, K10 red line).
//!
//! Zero symbolic or numerical computation happens here: classification inspects only the syntax
//! tree so the UI can render smart chips in `< 1 ms` per keystroke without ever spawning work.
//!
//! **K10 Invariant:** Every [`Classification`] emits at most **1 primary** chip and **at most 3
//! secondary** chips (`visible_chips().count() <= 4`). Any additional suggestions are placed in
//! [`Classification::overflow`] behind the `+ More` menu.

use std::collections::BTreeSet;

use mathrix_ir::{AngleMode, DomainMode, RelOp, SId, SNodeKind, SurfaceAst};

/// Maximum number of secondary chips permitted by ADR-0009 (K10).
pub const MAX_SECONDARY_CHIPS: usize = 3;

/// High-level syntactic classification of a user's worksheet input.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum InputKind {
    /// Exact integer literal (optionally negated or parenthesized), e.g. `257`, `-42`.
    Integer,
    /// Algebraic equation or inequality, e.g. `x^2 - 2 = 0`, `2*x + 1 < 5`.
    Equation,
    /// Polar curve definition `r = f(theta)` / `r = f(θ)` or `r(theta) = ...`.
    PolarCurve,
    /// Explicit symbolic differentiation call `diff(expr, var)`.
    DerivativeCall,
    /// Definite integral call `int(expr, var, a, b)` / `integrate(...)`.
    DefiniteIntegral,
    /// Ordinary differential equation containing a derivative, e.g. `diff(y, x) = y`.
    Ode,
    /// 2D point constructor `point(x, y)` or `polar(r, theta)`.
    Point2D,
    /// Dense matrix or vector literal `[[1, 2], [3, 4]]` or `[1, 2, 3]`.
    Matrix,
    /// Valid expression containing at least one free variable, e.g. `x^3 * sin(x)`.
    FunctionExpr,
    /// Valid constant expression without free variables (and not a bare integer), e.g. `sqrt(8) + 2`.
    ConstantExpr,
    /// Incomplete or syntactically invalid input containing [`SNodeKind::Error`].
    Invalid,
}

/// Stable identifier for a contextual smart chip.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChipId {
    /// Compute exact + guaranteed decimal value.
    Evaluate,
    /// Apply automatic symbolic simplification.
    Simplify,
    /// Expand products and integer powers.
    Expand,
    /// Show high-precision decimal approximation.
    Decimal,
    /// Differentiate symbolically with respect to a variable.
    Differentiate,
    /// Integrate symbolically.
    Integrate,
    /// Compute symbolic limit.
    Limit,
    /// Compute Taylor series expansion.
    TaylorSeries,
    /// Solve equation for a variable.
    Solve,
    /// Factor expression or polynomial.
    Factor,
    /// Plot 2D Cartesian graph.
    Plot2D,
    /// Plot 2D polar curve `r = f(θ)`.
    PlotPolar2D,
    /// Compute polar tangent slope `dy/dx`.
    PolarSlope,
    /// Compute polar enclosed area `1/2 ∫ r² dθ`.
    PolarArea,
    /// Convert between polar `(r, θ)` and Cartesian `(x, y)`.
    PolarToCartesian,
    /// Primality test for integers.
    IsPrime,
    /// Integer prime factorization.
    PrimeFactors,
    /// Euler's totient `φ(n)`.
    Totient,
    /// Positive divisors of an integer.
    Divisors,
    /// Matrix determinant `det(A)`.
    Det,
    /// Matrix inverse `A⁻¹` (`inv(A)`).
    MatInv,
    /// Reduced row echelon form `rref(A)`.
    Rref,
    /// Matrix eigenvalues `eig(A)`.
    Eig,
    /// Solve an ordinary differential equation.
    SolveOde,
    /// Re-evaluate in complex domain `ℂ`.
    ComputeInComplex,
    /// Calm one-click switch from Degree mode to Radian mode during calculus.
    SwitchToRadians,
}

/// Action dispatched when the user clicks a smart chip.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChipAction {
    /// Evaluate expression (exact + decimal).
    Evaluate,
    /// Run `SimplifyGoal::Auto`.
    Simplify,
    /// Run `SimplifyGoal::Expand`.
    Expand,
    /// Focus decimal approximation view.
    Decimal,
    /// Differentiate expression with respect to `var`.
    Differentiate {
        /// Differentiation variable name.
        var: String,
    },
    /// Integrate expression with respect to `var`.
    Integrate {
        /// Integration variable name.
        var: String,
    },
    /// Limit of expression in `var`.
    Limit {
        /// Limit variable name.
        var: String,
    },
    /// Taylor series in `var`.
    TaylorSeries {
        /// Expansion variable name.
        var: String,
    },
    /// Solve equation for `var`.
    Solve {
        /// Unknown variable name.
        var: String,
    },
    /// Factor expression.
    Factor,
    /// Open 2D Cartesian plot drawer (`SceneKind::Curve2D`).
    Plot2D {
        /// Independent variable name.
        var: String,
    },
    /// Open 2D Polar plot drawer (`SceneKind::Polar2D`).
    PlotPolar2D {
        /// Angular variable name (`"theta"` or `"θ"`).
        var: String,
    },
    /// Compute polar tangent slope `dy/dx` for `r(var)`.
    PolarSlope {
        /// Angular variable name (`"theta"` or `"θ"`).
        var: String,
    },
    /// Compute polar enclosed area for `r(var)`.
    PolarArea {
        /// Angular variable name (`"theta"` or `"θ"`).
        var: String,
    },
    /// Convert polar form / point to Cartesian coordinates.
    PolarToCartesian,
    /// Check integer primality.
    IsPrime,
    /// Factor integer into primes.
    PrimeFactors,
    /// Compute Euler's totient `φ(n)`.
    Totient,
    /// Enumerate integer divisors.
    Divisors,
    /// Matrix determinant `det(A)`.
    Det,
    /// Matrix inverse `inv(A)`.
    MatInv,
    /// Reduced row echelon form `rref(A)`.
    Rref,
    /// Matrix eigenvalues `eig(A)`.
    Eig,
    /// Solve ODE.
    SolveOde,
    /// Re-run calculation in `DomainMode::Complex`.
    ComputeInComplex,
    /// Switch worksheet angle mode to `AngleMode::Radian`.
    SwitchToRadians,
}

/// Descriptor for a single contextual smart chip.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChipSpec {
    /// Stable chip identifier.
    pub id: ChipId,
    /// Localization key under `[chips]` (or `[warnings]` for calm mode hints) in `locales/*.toml`.
    pub label_key: &'static str,
    /// Optional `{var}` substitution value for parameterized labels (e.g. `"Solve for {var}"`).
    pub label_arg: Option<String>,
    /// Action dispatched when clicked.
    pub action: ChipAction,
    /// `true` for the single bold primary chip; `false` for secondary/overflow chips.
    pub is_primary: bool,
}

impl ChipSpec {
    fn primary(id: ChipId, label_key: &'static str, action: ChipAction) -> Self {
        Self {
            id,
            label_key,
            label_arg: None,
            action,
            is_primary: true,
        }
    }

    fn primary_with_arg(
        id: ChipId,
        label_key: &'static str,
        arg: impl Into<String>,
        action: ChipAction,
    ) -> Self {
        Self {
            id,
            label_key,
            label_arg: Some(arg.into()),
            action,
            is_primary: true,
        }
    }

    fn secondary(id: ChipId, label_key: &'static str, action: ChipAction) -> Self {
        Self {
            id,
            label_key,
            label_arg: None,
            action,
            is_primary: false,
        }
    }

    fn secondary_with_arg(
        id: ChipId,
        label_key: &'static str,
        arg: impl Into<String>,
        action: ChipAction,
    ) -> Self {
        Self {
            id,
            label_key,
            label_arg: Some(arg.into()),
            action,
            is_primary: false,
        }
    }
}

/// Deterministic classification result and K10-bounded chip set (`1 primary + <=3 secondary`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Classification {
    /// Syntactic input category.
    pub kind: InputKind,
    /// Sorted unique free variable names present in the input.
    pub free_vars: Vec<String>,
    /// Single bold primary chip (`None` only for [`InputKind::Invalid`]).
    pub primary: Option<ChipSpec>,
    /// Secondary chips — strictly capped at [`MAX_SECONDARY_CHIPS`] (`<= 3`).
    pub secondary: Vec<ChipSpec>,
    /// Additional contextual actions tucked behind `+ More`.
    pub overflow: Vec<ChipSpec>,
}

impl Classification {
    /// Iterates over visible chips (`primary` followed by up to 3 `secondary` chips).
    pub fn visible_chips(&self) -> impl Iterator<Item = &ChipSpec> {
        self.primary.iter().chain(self.secondary.iter())
    }

    /// Returns `true` if additional chips exist in the `+ More` overflow menu.
    #[inline]
    pub fn has_overflow(&self) -> bool {
        !self.overflow.is_empty()
    }

    /// Returns the preferred primary variable name (e.g. `"x"` if present, else the first free
    /// variable in deterministic order).
    pub fn primary_var(&self) -> Option<&str> {
        preferred_var(&self.free_vars)
    }
}

/// Classifies `ast` deterministically in `< 1 ms` and builds a K10-compliant chip set.
pub fn classify(ast: &SurfaceAst) -> Classification {
    if ast.has_errors() {
        return Classification {
            kind: InputKind::Invalid,
            free_vars: Vec::new(),
            primary: None,
            secondary: Vec::new(),
            overflow: Vec::new(),
        };
    }

    let root = unwrap_parens(ast, ast.root);
    let mut vars = BTreeSet::new();
    collect_free_vars(ast, root, &mut vars);
    let free_vars: Vec<String> = vars.into_iter().collect();

    let kind = detect_kind(ast, root, &free_vars);
    let (primary, mut all_secondary) = build_chips(ast, root, kind, &free_vars);

    let overflow = if all_secondary.len() > MAX_SECONDARY_CHIPS {
        all_secondary.split_off(MAX_SECONDARY_CHIPS)
    } else {
        Vec::new()
    };

    Classification {
        kind,
        free_vars,
        primary,
        secondary: all_secondary,
        overflow,
    }
}

/// Returns the calm `"Switch to Radians"` hint chip when calculus is invoked in
/// [`AngleMode::Degree`] (ADR-0008).
pub fn degree_calculus_hint_chip(
    angle: AngleMode,
    calculus_with_deg_trig: bool,
) -> Option<ChipSpec> {
    if angle == AngleMode::Degree && calculus_with_deg_trig {
        Some(ChipSpec::secondary(
            ChipId::SwitchToRadians,
            "warnings.switch_to_rad",
            ChipAction::SwitchToRadians,
        ))
    } else {
        None
    }
}

/// Returns the `"Compute in ℂ"` hint chip when a result is undefined in [`DomainMode::Real`]
/// (ADR-0008).
pub fn complex_domain_hint_chip(domain: DomainMode) -> Option<ChipSpec> {
    if domain == DomainMode::Real {
        Some(ChipSpec::secondary(
            ChipId::ComputeInComplex,
            "warnings.compute_in_complex",
            ChipAction::ComputeInComplex,
        ))
    } else {
        None
    }
}

/// Extracts `(r_rhs, theta_var_name)` if `ast` is a polar curve equation such as
/// `r = 1 + cos(theta)`, `r = 2*sin(3*θ)`, or `r(theta) = 2`.
pub fn detect_polar_curve(ast: &SurfaceAst) -> Option<(SId, String)> {
    if ast.has_errors() {
        return None;
    }
    let root = unwrap_parens(ast, ast.root);
    let SNodeKind::Rel {
        op: RelOp::Eq,
        lhs,
        rhs,
    } = &ast.get(root).kind
    else {
        return None;
    };

    let lhs_unwrapped = unwrap_parens(ast, *lhs);
    match &ast.get(lhs_unwrapped).kind {
        SNodeKind::Ident(name) if name == "r" || name == "ρ" => {
            let mut rhs_vars = BTreeSet::new();
            collect_free_vars(ast, *rhs, &mut rhs_vars);
            // Constant-radius polar circle: `r = 3`, `r = 2*pi`.
            if rhs_vars.is_empty() {
                return Some((*rhs, "theta".to_owned()));
            }
            // Reject Cartesian variables (`r = x + 1`, `r = x + theta`).
            if rhs_vars
                .iter()
                .any(|v| matches!(v.as_str(), "x" | "y" | "z"))
            {
                return None;
            }
            find_polar_angle_var(&rhs_vars).map(|v| (*rhs, v))
        }
        SNodeKind::Call { name, args } if (name == "r" || name == "ρ") && args.len() == 1 => {
            let arg = unwrap_parens(ast, args[0]);
            if let SNodeKind::Ident(v) = &ast.get(arg).kind
                && is_polar_angle_name(v)
            {
                return Some((*rhs, v.clone()));
            }
            None
        }
        _ => None,
    }
}

fn detect_kind(ast: &SurfaceAst, root: SId, free_vars: &[String]) -> InputKind {
    if is_integer_literal(ast, root) {
        return InputKind::Integer;
    }

    match &ast.get(root).kind {
        SNodeKind::Rel { op, .. } => {
            if *op == RelOp::Eq && detect_polar_curve(ast).is_some() {
                return InputKind::PolarCurve;
            }
            if contains_diff_call(ast, root) {
                return InputKind::Ode;
            }
            InputKind::Equation
        }
        SNodeKind::Matrix { .. } => InputKind::Matrix,
        SNodeKind::Call { name, args } => {
            let lower = name.to_ascii_lowercase();
            match lower.as_str() {
                "diff" | "derivative" => InputKind::DerivativeCall,
                "int" | "integrate" if args.len() == 2 || args.len() >= 4 => {
                    InputKind::DefiniteIntegral
                }
                "limit" | "lim" if args.len() >= 3 => InputKind::ConstantExpr,
                "dsolve" | "rk45" => InputKind::ConstantExpr,
                "point" | "polar" | "cartesian" if args.len() == 2 => InputKind::Point2D,
                _ if !free_vars.is_empty() => InputKind::FunctionExpr,
                _ => InputKind::ConstantExpr,
            }
        }
        _ if !free_vars.is_empty() => InputKind::FunctionExpr,
        _ => InputKind::ConstantExpr,
    }
}

fn build_chips(
    ast: &SurfaceAst,
    root: SId,
    kind: InputKind,
    free_vars: &[String],
) -> (Option<ChipSpec>, Vec<ChipSpec>) {
    let var = preferred_var(free_vars).unwrap_or("x").to_owned();

    match kind {
        InputKind::PolarCurve => {
            let theta = detect_polar_curve(ast).map_or_else(|| "theta".to_owned(), |(_, t)| t);
            (
                Some(ChipSpec::primary(
                    ChipId::PlotPolar2D,
                    "chips.polar_plot",
                    ChipAction::PlotPolar2D { var: theta.clone() },
                )),
                vec![
                    ChipSpec::secondary(
                        ChipId::PolarSlope,
                        "chips.polar_slope",
                        ChipAction::PolarSlope { var: theta.clone() },
                    ),
                    ChipSpec::secondary(
                        ChipId::PolarArea,
                        "chips.polar_area",
                        ChipAction::PolarArea { var: theta.clone() },
                    ),
                    ChipSpec::secondary(
                        ChipId::PolarToCartesian,
                        "chips.polar_to_cartesian",
                        ChipAction::PolarToCartesian,
                    ),
                    // Overflow behind `+ More`
                    ChipSpec::secondary_with_arg(
                        ChipId::Differentiate,
                        "chips.differentiate_wrt",
                        theta.clone(),
                        ChipAction::Differentiate { var: theta },
                    ),
                    ChipSpec::secondary(ChipId::Simplify, "chips.simplify", ChipAction::Simplify),
                ],
            )
        }
        InputKind::Equation => (
            Some(ChipSpec::primary_with_arg(
                ChipId::Solve,
                "chips.solve_for",
                var.clone(),
                ChipAction::Solve { var: var.clone() },
            )),
            vec![
                ChipSpec::secondary(ChipId::Plot2D, "chips.plot_2d", ChipAction::Plot2D { var }),
                ChipSpec::secondary(ChipId::Factor, "chips.factor", ChipAction::Factor),
                ChipSpec::secondary(ChipId::Expand, "chips.expand", ChipAction::Expand),
                ChipSpec::secondary(ChipId::Simplify, "chips.simplify", ChipAction::Simplify),
            ],
        ),
        InputKind::Integer => (
            Some(ChipSpec::primary(
                ChipId::IsPrime,
                "chips.is_prime",
                ChipAction::IsPrime,
            )),
            vec![
                ChipSpec::secondary(
                    ChipId::PrimeFactors,
                    "chips.prime_factors",
                    ChipAction::PrimeFactors,
                ),
                ChipSpec::secondary(ChipId::Totient, "chips.totient", ChipAction::Totient),
                ChipSpec::secondary(ChipId::Divisors, "chips.divisors", ChipAction::Divisors),
                // Overflow behind `+ More` (keeps K10 `1 primary + <=3 secondary`).
                ChipSpec::secondary(ChipId::Decimal, "chips.decimal", ChipAction::Decimal),
            ],
        ),
        InputKind::DerivativeCall => {
            let diff_var = extract_diff_var(ast, root).unwrap_or(var);
            (
                Some(ChipSpec::primary(
                    ChipId::Evaluate,
                    "chips.evaluate",
                    ChipAction::Evaluate,
                )),
                vec![
                    ChipSpec::secondary(ChipId::Simplify, "chips.simplify", ChipAction::Simplify),
                    ChipSpec::secondary(
                        ChipId::Plot2D,
                        "chips.plot_2d",
                        ChipAction::Plot2D { var: diff_var },
                    ),
                    ChipSpec::secondary(ChipId::Expand, "chips.expand", ChipAction::Expand),
                ],
            )
        }
        InputKind::DefiniteIntegral => (
            Some(ChipSpec::primary(
                ChipId::Evaluate,
                "chips.evaluate",
                ChipAction::Evaluate,
            )),
            vec![
                ChipSpec::secondary(ChipId::Decimal, "chips.decimal", ChipAction::Decimal),
                ChipSpec::secondary(ChipId::Plot2D, "chips.plot_2d", ChipAction::Plot2D { var }),
            ],
        ),
        InputKind::Ode => (
            Some(ChipSpec::primary(
                ChipId::SolveOde,
                "chips.solve_ode",
                ChipAction::SolveOde,
            )),
            vec![
                ChipSpec::secondary(ChipId::Plot2D, "chips.plot_2d", ChipAction::Plot2D { var }),
                ChipSpec::secondary(ChipId::Simplify, "chips.simplify", ChipAction::Simplify),
            ],
        ),
        InputKind::Point2D => (
            Some(ChipSpec::primary(
                ChipId::PolarToCartesian,
                "chips.polar_to_cartesian",
                ChipAction::PolarToCartesian,
            )),
            vec![
                ChipSpec::secondary(ChipId::Plot2D, "chips.plot_2d", ChipAction::Plot2D { var }),
                ChipSpec::secondary(ChipId::Evaluate, "chips.evaluate", ChipAction::Evaluate),
            ],
        ),
        InputKind::Matrix => (
            Some(ChipSpec::primary(ChipId::Det, "chips.det", ChipAction::Det)),
            vec![
                ChipSpec::secondary(ChipId::MatInv, "chips.mat_inv", ChipAction::MatInv),
                ChipSpec::secondary(ChipId::Rref, "chips.rref", ChipAction::Rref),
                ChipSpec::secondary(ChipId::Eig, "chips.eig", ChipAction::Eig),
            ],
        ),
        InputKind::FunctionExpr => (
            Some(ChipSpec::primary(
                ChipId::Differentiate,
                "chips.derivative",
                ChipAction::Differentiate { var: var.clone() },
            )),
            vec![
                ChipSpec::secondary(
                    ChipId::Integrate,
                    "chips.integral",
                    ChipAction::Integrate { var: var.clone() },
                ),
                ChipSpec::secondary(ChipId::Simplify, "chips.simplify", ChipAction::Simplify),
                ChipSpec::secondary(
                    ChipId::Plot2D,
                    "chips.plot_2d",
                    ChipAction::Plot2D { var: var.clone() },
                ),
                // Overflow behind `+ More` (keeps K10 `1 primary + <=3 secondary`)
                ChipSpec::secondary(ChipId::Expand, "chips.expand", ChipAction::Expand),
                ChipSpec::secondary(ChipId::Factor, "chips.factor", ChipAction::Factor),
                ChipSpec::secondary(
                    ChipId::Limit,
                    "chips.limit",
                    ChipAction::Limit { var: var.clone() },
                ),
                ChipSpec::secondary(
                    ChipId::TaylorSeries,
                    "chips.taylor",
                    ChipAction::TaylorSeries { var },
                ),
            ],
        ),
        InputKind::ConstantExpr => (
            Some(ChipSpec::primary(
                ChipId::Evaluate,
                "chips.evaluate",
                ChipAction::Evaluate,
            )),
            vec![
                ChipSpec::secondary(ChipId::Simplify, "chips.simplify", ChipAction::Simplify),
                ChipSpec::secondary(ChipId::Decimal, "chips.decimal", ChipAction::Decimal),
                ChipSpec::secondary(ChipId::Expand, "chips.expand", ChipAction::Expand),
            ],
        ),
        InputKind::Invalid => (None, Vec::new()),
    }
}

fn unwrap_parens(ast: &SurfaceAst, mut id: SId) -> SId {
    while let SNodeKind::Paren(inner) = ast.get(id).kind {
        id = inner;
    }
    id
}

fn is_integer_literal(ast: &SurfaceAst, mut id: SId) -> bool {
    loop {
        match ast.get(id).kind {
            SNodeKind::IntLit(_) => return true,
            SNodeKind::Paren(inner) | SNodeKind::Neg(inner) | SNodeKind::Pos(inner) => id = inner,
            _ => return false,
        }
    }
}

fn is_polar_angle_name(name: &str) -> bool {
    matches!(name, "theta" | "θ" | "phi" | "φ" | "t")
}

fn find_polar_angle_var(vars: &BTreeSet<String>) -> Option<String> {
    for candidate in ["theta", "θ", "phi", "φ"] {
        if vars.contains(candidate) {
            return Some(candidate.to_owned());
        }
    }
    None
}

fn preferred_var(vars: &[String]) -> Option<&str> {
    for pref in ["x", "t", "theta", "θ", "y", "z", "n"] {
        if let Some(found) = vars.iter().find(|v| v.as_str() == pref) {
            return Some(found.as_str());
        }
    }
    vars.first().map(String::as_str)
}

fn extract_diff_var(ast: &SurfaceAst, root: SId) -> Option<String> {
    let SNodeKind::Call { args, .. } = &ast.get(root).kind else {
        return None;
    };
    let var_id = unwrap_parens(ast, *args.get(1)?);
    match &ast.get(var_id).kind {
        SNodeKind::Ident(name) => Some(name.clone()),
        _ => None,
    }
}

fn contains_diff_call(ast: &SurfaceAst, root: SId) -> bool {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        match &ast.get(id).kind {
            SNodeKind::Call { name, args } => {
                let lower = name.to_ascii_lowercase();
                if lower == "diff" || lower == "derivative" || name.ends_with('\'') {
                    return true;
                }
                stack.extend(args.iter().copied());
            }
            SNodeKind::Ident(name) if name.ends_with('\'') => return true,
            SNodeKind::Paren(a)
            | SNodeKind::Neg(a)
            | SNodeKind::Pos(a)
            | SNodeKind::Factorial(a)
            | SNodeKind::Degree(a) => stack.push(*a),
            SNodeKind::Add(a, b)
            | SNodeKind::Sub(a, b)
            | SNodeKind::Mul(a, b)
            | SNodeKind::ImplicitMul(a, b)
            | SNodeKind::Div(a, b)
            | SNodeKind::Pow(a, b)
            | SNodeKind::Rel { lhs: a, rhs: b, .. } => {
                stack.push(*a);
                stack.push(*b);
            }
            SNodeKind::Sqrt { index, radicand } => {
                if let Some(i) = index {
                    stack.push(*i);
                }
                stack.push(*radicand);
            }
            SNodeKind::Matrix { rows } => {
                for r in rows {
                    stack.extend(r.iter().copied());
                }
            }
            SNodeKind::IntLit(_)
            | SNodeKind::DecimalLit(_)
            | SNodeKind::Ident(_)
            | SNodeKind::Const(_)
            | SNodeKind::StrLit(_)
            | SNodeKind::Error(_) => {}
        }
    }
    false
}

fn collect_free_vars(ast: &SurfaceAst, root: SId, out: &mut BTreeSet<String>) {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        match &ast.get(id).kind {
            SNodeKind::Ident(name) => {
                out.insert(name.clone());
            }
            SNodeKind::Paren(a)
            | SNodeKind::Neg(a)
            | SNodeKind::Pos(a)
            | SNodeKind::Factorial(a)
            | SNodeKind::Degree(a) => stack.push(*a),
            SNodeKind::Add(a, b)
            | SNodeKind::Sub(a, b)
            | SNodeKind::Mul(a, b)
            | SNodeKind::ImplicitMul(a, b)
            | SNodeKind::Div(a, b)
            | SNodeKind::Pow(a, b)
            | SNodeKind::Rel { lhs: a, rhs: b, .. } => {
                stack.push(*a);
                stack.push(*b);
            }
            SNodeKind::Sqrt { index, radicand } => {
                if let Some(i) = index {
                    stack.push(*i);
                }
                stack.push(*radicand);
            }
            SNodeKind::Call { args, .. } => {
                stack.extend(args.iter().copied());
            }
            SNodeKind::Matrix { rows } => {
                for r in rows {
                    stack.extend(r.iter().copied());
                }
            }
            SNodeKind::IntLit(_)
            | SNodeKind::DecimalLit(_)
            | SNodeKind::Const(_)
            | SNodeKind::StrLit(_)
            | SNodeKind::Error(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use mathrix_syntax::{ParseConfig, parse};

    use super::*;

    fn classify_src(src: &str) -> Classification {
        let out = parse(src, &ParseConfig::default());
        classify(&out.ast)
    }

    #[test]
    fn k10_bounds_hold_across_all_input_kinds() {
        let cases = [
            ("257", InputKind::Integer),
            ("-42", InputKind::Integer),
            ("x^2 - 2 = 0", InputKind::Equation),
            ("r = 1 + cos(theta)", InputKind::PolarCurve),
            ("r = 2*sin(3*θ)", InputKind::PolarCurve),
            ("r(theta) = 3", InputKind::PolarCurve),
            ("diff(x^3 * sin(x), x)", InputKind::DerivativeCall),
            ("int(x^2, x, 0, 1)", InputKind::DefiniteIntegral),
            ("diff(y, x) = 2*y", InputKind::Ode),
            ("point(3, 4)", InputKind::Point2D),
            ("x^3 * sin(x)", InputKind::FunctionExpr),
            ("sqrt(8) + 2", InputKind::ConstantExpr),
            ("2^(2^30)", InputKind::ConstantExpr),
            ("1 + (", InputKind::Invalid),
        ];

        for (src, expected_kind) in cases {
            let c = classify_src(src);
            assert_eq!(c.kind, expected_kind, "wrong kind for `{src}`");
            assert!(
                c.secondary.len() <= MAX_SECONDARY_CHIPS,
                "K10 violated for `{src}`: {} secondary chips",
                c.secondary.len()
            );
            assert!(
                c.visible_chips().count() <= 1 + MAX_SECONDARY_CHIPS,
                "K10 visible count exceeded for `{src}`"
            );
            if expected_kind == InputKind::Invalid {
                assert!(c.primary.is_none());
            } else {
                assert!(c.primary.as_ref().is_some_and(|p| p.is_primary));
                assert!(c.secondary.iter().all(|s| !s.is_primary));
                assert!(c.overflow.iter().all(|s| !s.is_primary));
            }
        }
    }

    #[test]
    fn polar_curve_emits_polar_chips_and_detects_theta() {
        let c_ascii = classify_src("r = 1 + cos(theta)");
        assert_eq!(c_ascii.kind, InputKind::PolarCurve);
        assert_eq!(c_ascii.primary.as_ref().unwrap().id, ChipId::PlotPolar2D);
        let sec_ids: Vec<ChipId> = c_ascii.secondary.iter().map(|s| s.id).collect();
        assert_eq!(
            sec_ids,
            vec![
                ChipId::PolarSlope,
                ChipId::PolarArea,
                ChipId::PolarToCartesian
            ]
        );
        assert!(c_ascii.has_overflow());

        let c_unicode = classify_src("r = sin(2*θ)");
        assert_eq!(c_unicode.kind, InputKind::PolarCurve);
        assert_eq!(
            c_unicode.primary.as_ref().unwrap().action,
            ChipAction::PlotPolar2D {
                var: "θ".to_owned()
            }
        );

        // Constant-radius polar circle `r = 3` is a PolarCurve; Cartesian `r = x + 1` and
        // `y = 1 + cos(theta)` remain regular Equations.
        let c_circle = classify_src("r = 3");
        assert_eq!(c_circle.kind, InputKind::PolarCurve);
        assert_eq!(c_circle.primary.as_ref().unwrap().id, ChipId::PlotPolar2D);

        let c_cartesian = classify_src("r = x + 1");
        assert_eq!(c_cartesian.kind, InputKind::Equation);

        let c_y_eq = classify_src("y = 1 + cos(theta)");
        assert_eq!(c_y_eq.kind, InputKind::Equation);
    }

    #[test]
    fn equation_integer_and_expression_chips_match_spec() {
        let eq = classify_src("x^2 - 4 = 0");
        assert_eq!(eq.primary.as_ref().unwrap().id, ChipId::Solve);
        assert_eq!(eq.primary.as_ref().unwrap().label_arg.as_deref(), Some("x"));

        let int_c = classify_src("97");
        assert_eq!(int_c.primary.as_ref().unwrap().id, ChipId::IsPrime);
        assert_eq!(int_c.secondary[0].id, ChipId::PrimeFactors);
        assert_eq!(int_c.secondary[1].id, ChipId::Totient);
        assert_eq!(int_c.secondary[2].id, ChipId::Divisors);
        assert!(int_c.has_overflow());

        for sample in ["1729", "999983"] {
            let ic = classify_src(sample);
            assert_eq!(ic.kind, InputKind::Integer);
            assert_eq!(ic.primary.as_ref().unwrap().id, ChipId::IsPrime);
            assert_eq!(ic.secondary.len(), 3);
        }

        let expr = classify_src("x^3 * sin(x)");
        assert_eq!(expr.primary.as_ref().unwrap().id, ChipId::Differentiate);
        let sec_ids: Vec<ChipId> = expr.secondary.iter().map(|s| s.id).collect();
        assert_eq!(
            sec_ids,
            vec![ChipId::Integrate, ChipId::Simplify, ChipId::Plot2D]
        );
    }

    #[test]
    fn calm_mode_hint_chips_respect_active_modes() {
        assert!(degree_calculus_hint_chip(AngleMode::Degree, true).is_some());
        assert!(degree_calculus_hint_chip(AngleMode::Degree, false).is_none());
        assert!(degree_calculus_hint_chip(AngleMode::Radian, true).is_none());

        assert!(complex_domain_hint_chip(DomainMode::Real).is_some());
        assert!(complex_domain_hint_chip(DomainMode::Complex).is_none());
    }

    #[test]
    fn adversarial_huge_and_malformed_inputs_never_panic_or_break_k10() {
        let deep_parens = format!("{}1{}", "(".repeat(2000), ")".repeat(2000));
        let long_sum = vec!["x"; 2000].join("+");
        let malformed = [
            "",
            "   ",
            "(",
            "(1 + 2",
            "sin(x",
            "r = ",
            "= 5",
            "r = x + theta",
            &deep_parens,
            &long_sum,
        ];
        for src in malformed {
            let c = classify_src(src);
            assert!(
                c.secondary.len() <= MAX_SECONDARY_CHIPS,
                "K10 violated for input len {}",
                src.len()
            );
            assert!(c.visible_chips().count() <= 1 + MAX_SECONDARY_CHIPS);
        }
        // `r = x + theta` mixes Cartesian `x` so must remain Equation, not PolarCurve.
        assert_eq!(classify_src("r = x + theta").kind, InputKind::Equation);
        // `long_sum` of 2000 `x` terms must classify cleanly without stack overflow.
        assert_eq!(classify_src(&long_sum).kind, InputKind::FunctionExpr);
    }

    #[test]
    fn sprint9_indefinite_integral_and_limit_classify_as_evaluate_never_differentiate() {
        for src in [
            "integrate(cos(x), x)",
            "integrate(cosx, x)",
            "integral cosx",
            "int cos(x) dx",
            "limit(sin(x)/x, x, 0)",
        ] {
            let c = classify_src(src);
            assert_eq!(
                c.primary.as_ref().map(|p| &p.action),
                Some(&ChipAction::Evaluate),
                "expected primary Evaluate chip (never Differentiate) for `{src}`"
            );
        }
    }
}
