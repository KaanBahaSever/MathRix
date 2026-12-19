use std::cmp::Ordering;
use std::num::NonZeroU32;

use mathrix_num::{Integer, Rational};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::exec::Interrupted;
use crate::symbol::{SymbolId, SymbolTable};

/// Handle to an immutable, hash-consed [`Node`] inside a specific [`Arena`].
///
/// **Invariant (ADR-0003):** `ExprId` deliberately does **not** implement `PartialOrd` or `Ord`.
/// Ordering expressions by allocation ID leaks construction order into canonical form; always use
/// [`Arena::cmp`] with a [`SymbolTable`] instead.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ExprId(NonZeroU32);

impl ExprId {
    #[inline]
    fn from_index(idx: usize) -> Option<Self> {
        let raw = u32::try_from(idx.checked_add(1)?).ok()?;
        NonZeroU32::new(raw).map(Self)
    }

    #[inline]
    fn index(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

/// Built-in mathematical constants in `CoreIR`.
///
/// Fixed canonical rank order (Cohen / ADR-0003):
/// `Pi < E < EulerGamma < I < Infinity < Undefined`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Constant {
    /// Archimedes' constant `π`.
    Pi,
    /// Euler's number `e`.
    E,
    /// Euler–Mascheroni constant `γ`.
    EulerGamma,
    /// Imaginary unit `i`.
    I,
    /// Unsigned / positive infinity `∞`.
    Infinity,
    /// Undefined value (`0/0`, `0^0`, out-of-domain real values).
    Undefined,
    /// Boolean truth constant (`true`).
    True,
    /// Boolean falsity constant (`false`).
    False,
}

impl Constant {
    /// Canonical sort rank (`Pi < E < EulerGamma < I < Infinity < Undefined < True < False`).
    #[inline]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Pi => 0,
            Self::E => 1,
            Self::EulerGamma => 2,
            Self::I => 3,
            Self::Infinity => 4,
            Self::Undefined => 5,
            Self::True => 6,
            Self::False => 7,
        }
    }

    /// Canonical code name for this constant.
    #[inline]
    pub const fn code_name(self) -> &'static str {
        match self {
            Self::Pi => "pi",
            Self::E => "e",
            Self::EulerGamma => "gamma",
            Self::I => "i",
            Self::Infinity => "inf",
            Self::Undefined => "undefined",
            Self::True => "true",
            Self::False => "false",
        }
    }
}

/// Built-in functions available in `CoreIR`.
///
/// Note: `sqrt(x)` is **not** a [`BuiltinFn`] — it lowers directly to `Pow(x, 1/2)`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum BuiltinFn {
    /// Absolute value `|x|`.
    Abs,
    /// Sine (argument in radians in `CoreIR`).
    Sin,
    /// Cosine (argument in radians in `CoreIR`).
    Cos,
    /// Tangent (argument in radians in `CoreIR`).
    Tan,
    /// Cotangent `cot(x) = cos(x) / sin(x)` (argument in radians in `CoreIR`).
    Cot,
    /// Inverse sine `asin(x)` (principal value in `[-π/2, π/2]`).
    Asin,
    /// Inverse cosine `acos(x)` (principal value in `[0, π]`).
    Acos,
    /// Inverse tangent `atan(x)` (principal value in `(-π/2, π/2)`).
    Atan,
    /// Hyperbolic sine `sinh(x)`.
    Sinh,
    /// Hyperbolic cosine `cosh(x)`.
    Cosh,
    /// Hyperbolic tangent `tanh(x)`.
    Tanh,
    /// Exponential `exp(x)`.
    Exp,
    /// Natural logarithm `ln(x)`.
    Ln,
    /// Base-10 logarithm `log(x)`.
    Log10,
    /// Logarithm with explicit base `log(base, x)`.
    LogBase,
    /// Factorial `n!`.
    Factorial,
    /// Binomial coefficient / combination `comb(n, k) = C(n, k)`.
    Comb,
    /// Ordered k-permutation `perm(n, k) = P(n, k)`.
    Perm,
    /// Symbolic differentiation `diff(expr, var[, order])`.
    Diff,
    /// Symbolic indefinite or definite integral `integrate(expr, var[, a, b])`.
    Integrate,
    /// Symbolic limit `limit(expr, var, point[, dir])`.
    Limit,
    /// Explicit expansion request `expand(expr)`.
    Expand,
    /// Explicit simplification request `simplify(expr)`.
    Simplify,
    /// Ordered value list / tuple `list(a, b, ...)`.
    List,
    /// Primality test `isprime(n)`.
    IsPrime,
    /// Integer prime factorization `factor(n)`.
    Factor,
    /// Greatest common divisor `gcd(a, b, ...)`.
    Gcd,
    /// Least common multiple `lcm(a, b, ...)`.
    Lcm,
    /// Extended Euclidean algorithm `egcd(a, b)` returning `list(g, x, y)`.
    Egcd,
    /// Modular exponentiation `modpow(base, exp, m)`.
    ModPow,
    /// Modular multiplicative inverse `modinv(a, m)`.
    ModInv,
    /// Euler's totient function `totient(n)` / `phi(n)`.
    Totient,
    /// Sorted positive divisors `divisors(n)`.
    Divisors,
    /// Chinese Remainder Theorem `crt(a1, m1, a2, m2)`.
    Crt,
    /// Jacobi / Legendre symbol `jacobi(a, n)`.
    Jacobi,
    /// Matrix determinant `det(A)`.
    Det,
    /// Matrix inverse `inv(A)`.
    Inv,
    /// Matrix transpose `transpose(A)`.
    Transpose,
    /// Matrix trace `trace(A)`.
    Trace,
    /// Matrix rank `rank(A)`.
    Rank,
    /// Reduced row echelon form `rref(A)`.
    Rref,
    /// Matrix eigenvalues `eig(A)`.
    Eig,
    /// Matrix nullspace basis `nullspace(A)`.
    Nullspace,
    /// Partial-pivoted LU factorization `lu(A)`.
    Lu,
    /// Householder QR factorization `qr(A)`.
    Qr,
    /// Singular values `svd(A)`.
    Svd,
    /// Vector dot product `dot(u, v)`.
    Dot,
    /// 3D vector cross product `cross(u, v)`.
    Cross,
    /// Euclidean vector / Frobenius matrix norm `norm(v)`.
    Norm,
    /// Exact linear system solver `matsolve(A, b)`.
    MatSolve,
    /// Physical SI unit conversion `convert(value, "from", "to")`.
    UnitConvert,
    /// Symbolic ODE solver `dsolve(eq, y, x[, ic1[, ic2]])`.
    DSolve,
    /// Numerical Dormand–Prince RK45 ODE solver `rk45(rhs, x, y, x0, y0, x1)`.
    Rk45,
    /// Dynamic FLINT 3 / Arb bridge diagnostic status `flint_status()`.
    FlintStatus,
    /// Deterministic seeded Monte Carlo integral `mc_integrate(expr, var, a, b[, samples[, seed]])`.
    McIntegrate,
    /// Bisection root-finder `root_bisect(expr, var, a, b[, tol[, max_iter]])`.
    RootBisect,
    /// Newton–Raphson root-finder `root_newton(expr, var, x0[, tol[, max_iter]])`.
    RootNewton,
    /// Secant root-finder `root_secant(expr, var, x0, x1[, tol[, max_iter]])`.
    RootSecant,
    /// Fixed-point iteration `fixed_point(g_expr, var, x0[, tol[, max_iter]])`.
    FixedPoint,
    /// Exact rational Lagrange interpolating polynomial `interp_lagrange(xs, ys[, var])`.
    InterpLagrange,
    /// Composite Simpson quadrature `quad_simpson(expr, var, a, b[, n])`.
    QuadSimpson,
    /// Gauss–Legendre quadrature `quad_gauss(expr, var, a, b[, order])`.
    QuadGauss,
    /// Exact rational 2-Phase Simplex LP `lp_solve(c, A, b)`.
    LpSolve,
    /// Exact rational Branch-and-Bound ILP `ilp_solve(c, A, b)`.
    IlpSolve,
    /// Net Present Value `npv(rate, cashflows)`.
    Npv,
    /// Internal Rate of Return `irr(cashflows)`.
    Irr,
    /// Loan amortization summary `amortize(principal, periodic_rate, periods)`.
    Amortize,
    /// Black–Scholes European option prices & Greeks `black_scholes(S, K, r, sigma, T)`.
    BlackScholes,
    /// Symbolic 3D Frenet–Serret frame, curvature, and torsion `frenet([x,y,z], t)`.
    Frenet,
    /// Symbolic surface fundamental forms and Gaussian/Mean curvatures `surface_curvature([x,y,z], u, v)`.
    SurfaceCurvature,
    /// Exact rational conic section classifier `conic_classify(A, B, C, D, E, F)`.
    ConicClassify,
    /// Exact 2D Euclidean isometry `isometry_2d(kind, params, [x, y])`.
    Isometry2D,
    /// Complex isolated pole residue `residue(expr, z, z0)`.
    Residue,
    /// Elliptic curve point addition over `𝔽_p` `ec_add(p, a, b, x1, y1, x2, y2)`.
    EcAdd,
    /// Elliptic curve scalar multiplication over `𝔽_p` `ec_mul(p, a, b, k, x, y)`.
    EcMul,
    /// Enumerate points and group order of `E(𝔽_p)` `ec_points(p, a, b)`.
    EcPoints,
    /// Diffie–Hellman key exchange `dh_exchange(p, g, a, b)`.
    DhExchange,
    /// FIPS-197 AES `SubBytes` S-Box `aes_sbox(byte)`.
    AesSbox,
    /// AES GF(2^8) polynomial multiplication `aes_gf_mul(a, b)`.
    AesGfMul,
    /// Linear Feedback Shift Register `lfsr(taps, seed, steps)`.
    Lfsr,
    /// Hamming(7,4) error-correcting encoder `hamming_encode(bits)`.
    HammingEncode,
    /// Hamming(7,4) syndrome decoder `hamming_decode(bits)`.
    HammingDecode,
    /// Minimum Hamming distance `d_min` of a binary linear code `linear_code_weight(G)`.
    LinearCodeWeight,
    /// Exact 1D Lebesgue measure `lebesgue_measure(set)`.
    LebesgueMeasure,
    /// Exact 1D topological/Borel classification `set_classify(set)`.
    SetClassify,
    /// Finite topology axiom & separation verification `topology_check(n, opens)`.
    TopologyCheck,
    /// Closure of subset in a finite topology `topology_closure(n, opens, subset)`.
    TopologyClosure,
    /// Interior of subset in a finite topology `topology_interior(n, opens, subset)`.
    TopologyInterior,
    /// Boundary of subset in a finite topology `topology_boundary(n, opens, subset)`.
    TopologyBoundary,
    /// Finite σ-algebra axiom verification `sigma_algebra_check(n, family)`.
    SigmaAlgebraCheck,
    /// Minimal-atom σ-algebra generation `sigma_algebra_generate(n, generators)`.
    SigmaAlgebraGenerate,
    /// Finite group Cayley table verifier `group_check(table)`.
    GroupCheck,
    /// Finite ring/field Cayley table verifier `ring_check(add_table, mul_table)`.
    RingCheck,
    /// Propositional logic tautology checker `tautology(formula)`.
    Tautology,
    /// Propositional logic satisfiability checker `sat(formula)`.
    Sat,
    /// Propositional logic truth table `truth_table(formula)`.
    TruthTable,
    /// Layer 1 three-valued decision engine `decide(claim)`.
    Decide,
    /// Layer 1 proof engine alias `prove(claim)`.
    Prove,
    /// Layer 2 interactive line-by-line proof checker `proof_check(steps)`.
    ProofCheck,
    /// Arithmetic mean `mean(data)`.
    Mean,
    /// Sample variance `variance(data)`.
    Variance,
    /// Sample standard deviation `stddev(data)`.
    StdDev,
    /// Median `median(data)`.
    Median,
    /// Linear-interpolated quantile `quantile(data, q)`.
    Quantile,
    /// Sample covariance `cov(xs, ys)`.
    Cov,
    /// Pearson correlation `corr(xs, ys)`.
    Corr,
    /// Ordinary least-squares linear regression `linreg(xs, ys)`.
    LinReg,
    /// Normal distribution PDF `normal_pdf(x[, mu, sigma])`.
    NormalPdf,
    /// Normal distribution CDF `normal_cdf(x[, mu, sigma])`.
    NormalCdf,
    /// Inverse normal CDF `normal_inv(p[, mu, sigma])`.
    NormalInv,
    /// Binomial distribution PMF `binom_pmf(k, n, p)`.
    BinomPmf,
    /// Binomial distribution CDF `binom_cdf(k, n, p)`.
    BinomCdf,
    /// Poisson distribution PMF `poisson_pmf(k, lambda)`.
    PoissonPmf,
    /// Poisson distribution CDF `poisson_cdf(k, lambda)`.
    PoissonCdf,
    /// Exponential distribution PDF `exp_pdf(x, lambda)`.
    ExpPdf,
    /// Exponential distribution CDF `exp_cdf(x, lambda)`.
    ExpCdf,
    /// Chi-squared distribution CDF `chi2_cdf(x, df)`.
    Chi2Cdf,
    /// Student-t distribution CDF `student_t_cdf(t, df)`.
    StudentTCdf,
    /// One-sample Z hypothesis test `z_test(sample_mean, mu0, sigma, n)`.
    ZTest,
    /// One-sample Student-t hypothesis test `t_test(data, mu0)`.
    TTest,
    /// Pearson Chi-squared goodness-of-fit test `chi2_test(observed, expected)`.
    Chi2Test,
    /// Exact rational Markov chain stationary distribution `markov_stationary(P)`.
    MarkovStationary,
    /// Exact rational absorbing Markov chain `(N, B)` analysis `markov_absorbing(P)`.
    MarkovAbsorbing,
    /// Exact rational M/M/1 queueing metrics `queue_mm1(lambda, mu)`.
    QueueMm1,
    /// Exact rational M/M/c Erlang-C queueing metrics `queue_mmc(lambda, mu, c)`.
    QueueMmc,
    /// Convexity test via 2nd derivative / Hessian PSD `is_convex(expr, var_or_vars)`.
    IsConvex,
    /// 1D explicit heat PDE solver with CFL check `pde_heat_1d(alpha, L, nx, dt, steps, ic, x)`.
    PdeHeat1D,
    /// 1D explicit wave PDE solver with CFL check `pde_wave_1d(c, L, nx, dt, steps, ic, x)`.
    PdeWave1D,
    /// 2D Laplace PDE solver `pde_laplace_2d(nx, ny, top, bottom, left, right[, max_iter])`.
    PdeLaplace2D,
    /// Exact/multi-solution triangle solver `triangle_solve(kind, p1, p2, p3)`.
    TriangleSolve,
    /// 2D/3D geometric constraint Levenberg-Marquardt solver `geom_solve(points, constraints)`.
    GeomSolve,
    /// Emit Lean 4 theorem source from a mathematical claim `lean_emit(claim[, name])`.
    LeanEmit,
    /// Verify a claim via external Lean 4 LSP server `lean_verify(claim[, name])`.
    LeanVerify,
}

impl BuiltinFn {
    /// Canonical lowercase function name used for sorting and code printing.
    #[inline]
    pub const fn code_name(self) -> &'static str {
        match self {
            Self::Abs => "abs",
            Self::Sin => "sin",
            Self::Cos => "cos",
            Self::Tan => "tan",
            Self::Cot => "cot",
            Self::Asin => "asin",
            Self::Acos => "acos",
            Self::Atan => "atan",
            Self::Sinh => "sinh",
            Self::Cosh => "cosh",
            Self::Tanh => "tanh",
            Self::Exp => "exp",
            Self::Ln => "ln",
            Self::Log10 | Self::LogBase => "log",
            Self::Factorial => "factorial",
            Self::Comb => "comb",
            Self::Perm => "perm",
            Self::Diff => "diff",
            Self::Integrate => "integrate",
            Self::Limit => "limit",
            Self::Expand => "expand",
            Self::Simplify => "simplify",
            Self::List => "list",
            Self::IsPrime => "isprime",
            Self::Factor => "factor",
            Self::Gcd => "gcd",
            Self::Lcm => "lcm",
            Self::Egcd => "egcd",
            Self::ModPow => "modpow",
            Self::ModInv => "modinv",
            Self::Totient => "totient",
            Self::Divisors => "divisors",
            Self::Crt => "crt",
            Self::Jacobi => "jacobi",
            Self::Det => "det",
            Self::Inv => "inv",
            Self::Transpose => "transpose",
            Self::Trace => "trace",
            Self::Rank => "rank",
            Self::Rref => "rref",
            Self::Eig => "eig",
            Self::Nullspace => "nullspace",
            Self::Lu => "lu",
            Self::Qr => "qr",
            Self::Svd => "svd",
            Self::Dot => "dot",
            Self::Cross => "cross",
            Self::Norm => "norm",
            Self::MatSolve => "matsolve",
            Self::UnitConvert => "convert",
            Self::DSolve => "dsolve",
            Self::Rk45 => "rk45",
            Self::FlintStatus => "flint_status",
            Self::McIntegrate => "mc_integrate",
            Self::RootBisect => "root_bisect",
            Self::RootNewton => "root_newton",
            Self::RootSecant => "root_secant",
            Self::FixedPoint => "fixed_point",
            Self::InterpLagrange => "interp_lagrange",
            Self::QuadSimpson => "quad_simpson",
            Self::QuadGauss => "quad_gauss",
            Self::LpSolve => "lp_solve",
            Self::IlpSolve => "ilp_solve",
            Self::Npv => "npv",
            Self::Irr => "irr",
            Self::Amortize => "amortize",
            Self::BlackScholes => "black_scholes",
            Self::Frenet => "frenet",
            Self::SurfaceCurvature => "surface_curvature",
            Self::ConicClassify => "conic_classify",
            Self::Isometry2D => "isometry_2d",
            Self::Residue => "residue",
            Self::EcAdd => "ec_add",
            Self::EcMul => "ec_mul",
            Self::EcPoints => "ec_points",
            Self::DhExchange => "dh_exchange",
            Self::AesSbox => "aes_sbox",
            Self::AesGfMul => "aes_gf_mul",
            Self::Lfsr => "lfsr",
            Self::HammingEncode => "hamming_encode",
            Self::HammingDecode => "hamming_decode",
            Self::LinearCodeWeight => "linear_code_weight",
            Self::LebesgueMeasure => "lebesgue_measure",
            Self::SetClassify => "set_classify",
            Self::TopologyCheck => "topology_check",
            Self::TopologyClosure => "topology_closure",
            Self::TopologyInterior => "topology_interior",
            Self::TopologyBoundary => "topology_boundary",
            Self::SigmaAlgebraCheck => "sigma_algebra_check",
            Self::SigmaAlgebraGenerate => "sigma_algebra_generate",
            Self::GroupCheck => "group_check",
            Self::RingCheck => "ring_check",
            Self::Tautology => "tautology",
            Self::Sat => "sat",
            Self::TruthTable => "truth_table",
            Self::Decide => "decide",
            Self::Prove => "prove",
            Self::ProofCheck => "proof_check",
            Self::Mean => "mean",
            Self::Variance => "variance",
            Self::StdDev => "stddev",
            Self::Median => "median",
            Self::Quantile => "quantile",
            Self::Cov => "cov",
            Self::Corr => "corr",
            Self::LinReg => "linreg",
            Self::NormalPdf => "normal_pdf",
            Self::NormalCdf => "normal_cdf",
            Self::NormalInv => "normal_inv",
            Self::BinomPmf => "binom_pmf",
            Self::BinomCdf => "binom_cdf",
            Self::PoissonPmf => "poisson_pmf",
            Self::PoissonCdf => "poisson_cdf",
            Self::ExpPdf => "exp_pdf",
            Self::ExpCdf => "exp_cdf",
            Self::Chi2Cdf => "chi2_cdf",
            Self::StudentTCdf => "student_t_cdf",
            Self::ZTest => "z_test",
            Self::TTest => "t_test",
            Self::Chi2Test => "chi2_test",
            Self::MarkovStationary => "markov_stationary",
            Self::MarkovAbsorbing => "markov_absorbing",
            Self::QueueMm1 => "queue_mm1",
            Self::QueueMmc => "queue_mmc",
            Self::IsConvex => "is_convex",
            Self::PdeHeat1D => "pde_heat_1d",
            Self::PdeWave1D => "pde_wave_1d",
            Self::PdeLaplace2D => "pde_laplace_2d",
            Self::TriangleSolve => "triangle_solve",
            Self::GeomSolve => "geom_solve",
            Self::LeanEmit => "lean_emit",
            Self::LeanVerify => "lean_verify",
        }
    }

    /// Returns `true` if this is a forward trigonometric function whose argument is an angle.
    #[inline]
    pub const fn is_forward_trig(self) -> bool {
        matches!(self, Self::Sin | Self::Cos | Self::Tan | Self::Cot)
    }

    /// Looks up a builtin by canonical lowercase identifier and arity.
    pub fn from_name_and_arity(name: &str, arity: usize) -> Option<Self> {
        match (name, arity) {
            ("abs", 1) => Some(Self::Abs),
            ("sin", 1) => Some(Self::Sin),
            ("cos", 1) => Some(Self::Cos),
            ("tan", 1) => Some(Self::Tan),
            ("cot", 1) => Some(Self::Cot),
            ("asin" | "arcsin", 1) => Some(Self::Asin),
            ("acos" | "arccos", 1) => Some(Self::Acos),
            ("atan" | "arctan", 1) => Some(Self::Atan),
            ("sinh", 1) => Some(Self::Sinh),
            ("cosh", 1) => Some(Self::Cosh),
            ("tanh", 1) => Some(Self::Tanh),
            ("exp", 1) => Some(Self::Exp),
            ("ln", 1) => Some(Self::Ln),
            ("log" | "log10", 1) => Some(Self::Log10),
            ("log", 2) => Some(Self::LogBase),
            ("factorial", 1) => Some(Self::Factorial),
            ("comb" | "ncr" | "binomial", 2) => Some(Self::Comb),
            ("perm" | "npr", 2) => Some(Self::Perm),
            ("diff", 2 | 3) => Some(Self::Diff),
            ("integrate" | "int", 2 | 4) => Some(Self::Integrate),
            ("limit" | "lim", 3 | 4) => Some(Self::Limit),
            ("expand", 1) => Some(Self::Expand),
            ("simplify", 1) => Some(Self::Simplify),
            ("list", _) => Some(Self::List),
            ("isprime", 1) => Some(Self::IsPrime),
            ("factor", 1) => Some(Self::Factor),
            ("gcd", n) if n >= 2 => Some(Self::Gcd),
            ("lcm", n) if n >= 2 => Some(Self::Lcm),
            ("egcd", 2) => Some(Self::Egcd),
            ("modpow", 3) => Some(Self::ModPow),
            ("modinv", 2) => Some(Self::ModInv),
            ("totient" | "phi", 1) => Some(Self::Totient),
            ("divisors", 1) => Some(Self::Divisors),
            ("crt", 4) => Some(Self::Crt),
            ("jacobi", 2) => Some(Self::Jacobi),
            ("det", 1) => Some(Self::Det),
            ("inv", 1) => Some(Self::Inv),
            ("transpose" | "trans", 1) => Some(Self::Transpose),
            ("trace" | "tr", 1) => Some(Self::Trace),
            ("rank", 1) => Some(Self::Rank),
            ("rref", 1) => Some(Self::Rref),
            ("eig" | "eigenvalues", 1) => Some(Self::Eig),
            ("nullspace" | "ker" | "kernel", 1) => Some(Self::Nullspace),
            ("lu", 1) => Some(Self::Lu),
            ("qr", 1) => Some(Self::Qr),
            ("svd", 1) => Some(Self::Svd),
            ("dot", 2) => Some(Self::Dot),
            ("cross", 2) => Some(Self::Cross),
            ("norm", 1) => Some(Self::Norm),
            ("matsolve" | "linsolve", 2) => Some(Self::MatSolve),
            ("convert", 3) => Some(Self::UnitConvert),
            ("dsolve", 3..=5) => Some(Self::DSolve),
            ("rk45", 6) => Some(Self::Rk45),
            ("flint_status", 0) => Some(Self::FlintStatus),
            ("mc_integrate" | "monte_carlo", 4..=6) => Some(Self::McIntegrate),
            ("root_bisect" | "bisect", 4..=6) => Some(Self::RootBisect),
            ("root_newton" | "newton", 3..=5) => Some(Self::RootNewton),
            ("root_secant" | "secant", 4..=6) => Some(Self::RootSecant),
            ("fixed_point", 3..=5) => Some(Self::FixedPoint),
            ("interp_lagrange" | "lagrange", 2..=3) => Some(Self::InterpLagrange),
            ("quad_simpson" | "simpson", 4..=5) => Some(Self::QuadSimpson),
            ("quad_gauss" | "gauss_quad", 4..=5) => Some(Self::QuadGauss),
            ("lp_solve", 3) => Some(Self::LpSolve),
            ("ilp_solve", 3) => Some(Self::IlpSolve),
            ("npv", 2) => Some(Self::Npv),
            ("irr", 1) => Some(Self::Irr),
            ("amortize", 3) => Some(Self::Amortize),
            ("black_scholes", 5) => Some(Self::BlackScholes),
            ("frenet", 2) => Some(Self::Frenet),
            ("surface_curvature", 3) => Some(Self::SurfaceCurvature),
            ("conic_classify", 6) => Some(Self::ConicClassify),
            ("isometry_2d", 3) => Some(Self::Isometry2D),
            ("residue", 3) => Some(Self::Residue),
            ("ec_add", 7) => Some(Self::EcAdd),
            ("ec_mul", 6) => Some(Self::EcMul),
            ("ec_points", 3) => Some(Self::EcPoints),
            ("dh_exchange", 4) => Some(Self::DhExchange),
            ("aes_sbox", 1) => Some(Self::AesSbox),
            ("aes_gf_mul", 2) => Some(Self::AesGfMul),
            ("lfsr", 3) => Some(Self::Lfsr),
            ("hamming_encode", 1) => Some(Self::HammingEncode),
            ("hamming_decode", 1) => Some(Self::HammingDecode),
            ("linear_code_weight", 1) => Some(Self::LinearCodeWeight),
            ("lebesgue_measure", 1) => Some(Self::LebesgueMeasure),
            ("set_classify", 1) => Some(Self::SetClassify),
            ("topology_check", 2) => Some(Self::TopologyCheck),
            ("topology_closure", 3) => Some(Self::TopologyClosure),
            ("topology_interior", 3) => Some(Self::TopologyInterior),
            ("topology_boundary", 3) => Some(Self::TopologyBoundary),
            ("sigma_algebra_check", 2) => Some(Self::SigmaAlgebraCheck),
            ("sigma_algebra_generate", 2) => Some(Self::SigmaAlgebraGenerate),
            ("group_check", 1) => Some(Self::GroupCheck),
            ("ring_check", 2) => Some(Self::RingCheck),
            ("tautology", 1) => Some(Self::Tautology),
            ("sat", 1) => Some(Self::Sat),
            ("truth_table", 1) => Some(Self::TruthTable),
            ("decide", 1) => Some(Self::Decide),
            ("prove", 1) => Some(Self::Prove),
            ("proof_check", 1) => Some(Self::ProofCheck),
            ("mean", 1) => Some(Self::Mean),
            ("variance" | "var", 1) => Some(Self::Variance),
            ("stddev" | "std", 1) => Some(Self::StdDev),
            ("median", 1) => Some(Self::Median),
            ("quantile", 2) => Some(Self::Quantile),
            ("cov", 2) => Some(Self::Cov),
            ("corr", 2) => Some(Self::Corr),
            ("linreg", 2) => Some(Self::LinReg),
            ("normal_pdf", 1..=3) => Some(Self::NormalPdf),
            ("normal_cdf", 1..=3) => Some(Self::NormalCdf),
            ("normal_inv", 1..=3) => Some(Self::NormalInv),
            ("binom_pmf", 3) => Some(Self::BinomPmf),
            ("binom_cdf", 3) => Some(Self::BinomCdf),
            ("poisson_pmf", 2) => Some(Self::PoissonPmf),
            ("poisson_cdf", 2) => Some(Self::PoissonCdf),
            ("exp_pdf", 2) => Some(Self::ExpPdf),
            ("exp_cdf", 2) => Some(Self::ExpCdf),
            ("chi2_cdf", 2) => Some(Self::Chi2Cdf),
            ("student_t_cdf", 2) => Some(Self::StudentTCdf),
            ("z_test", 4) => Some(Self::ZTest),
            ("t_test", 2) => Some(Self::TTest),
            ("chi2_test", 2) => Some(Self::Chi2Test),
            ("markov_stationary", 1) => Some(Self::MarkovStationary),
            ("markov_absorbing", 1) => Some(Self::MarkovAbsorbing),
            ("queue_mm1", 2) => Some(Self::QueueMm1),
            ("queue_mmc", 3) => Some(Self::QueueMmc),
            ("is_convex", 2) => Some(Self::IsConvex),
            ("pde_heat_1d", 7) => Some(Self::PdeHeat1D),
            ("pde_wave_1d", 7) => Some(Self::PdeWave1D),
            ("pde_laplace_2d", 6..=7) => Some(Self::PdeLaplace2D),
            ("triangle_solve", 4) => Some(Self::TriangleSolve),
            ("geom_solve", 2) => Some(Self::GeomSolve),
            ("lean_emit", 1..=2) => Some(Self::LeanEmit),
            ("lean_verify", 1..=2) => Some(Self::LeanVerify),
            _ => None,
        }
    }
}

/// Function head inside [`Node::Apply`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Func {
    /// Known built-in function.
    Builtin(BuiltinFn),
    /// User-defined or uninterpreted symbolic function.
    User(SymbolId),
}

/// Relational operators in `CoreIR`.
///
/// Fixed canonical rank order: `Eq < Ne < Lt < Le < Gt < Ge`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum RelOp {
    /// `=`
    Eq,
    /// `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
}

impl RelOp {
    /// Canonical sort rank (`Eq < Ne < Lt < Le < Gt < Ge`).
    #[inline]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Eq => 0,
            Self::Ne => 1,
            Self::Lt => 2,
            Self::Le => 3,
            Self::Gt => 4,
            Self::Ge => 5,
        }
    }
}

/// Canonical `CoreIR` expression node stored in [`Arena`].
///
/// Every interned node satisfies Structural Normal Form (SNF, Sprint 1 Contract §2.3):
/// - [`Node::Rational`] never has denominator `1` (normalized to [`Node::Integer`]).
/// - [`Node::Add`] and [`Node::Mul`] are flattened (no direct `Add` inside `Add`, no `Mul` inside
///   `Mul`) and always have `len >= 2`.
/// - No `Sub`, `Div`, `Neg`, or `Sqrt` nodes exist.
/// - `Pow(x, 1)` collapses to `x`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Node {
    /// Exact integer.
    Integer(Integer),
    /// Exact reduced rational with denominator `> 1`.
    Rational(Rational),
    /// Symbolic variable.
    Symbol(SymbolId),
    /// Built-in mathematical constant.
    Constant(Constant),
    /// Flattened n-ary sum (`len >= 2`).
    Add(Box<[ExprId]>),
    /// Flattened n-ary product (`len >= 2`).
    Mul(Box<[ExprId]>),
    /// Exponentiation `base ^ exp` (`exp != 1`).
    Pow(ExprId, ExprId),
    /// Function application `f(args...)`.
    Apply(Func, Box<[ExprId]>),
    /// Binary relation `lhs op rhs`.
    Rel(RelOp, ExprId, ExprId),
    /// Dense row-major `rows × cols` matrix (`entries.len() == usize::from(rows) * usize::from(cols)`).
    Matrix {
        /// Number of rows (`>= 1`).
        rows: u16,
        /// Number of columns (`>= 1`).
        cols: u16,
        /// Row-major entries.
        entries: Box<[ExprId]>,
    },
    /// Immutable UTF-8 string literal (e.g. SI unit specifier `"m/s^2"`).
    Str(Box<str>),
}

/// Resource limits for a single per-job [`Arena`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ArenaLimits {
    /// Maximum distinct interned nodes before [`Arena::intern`] returns
    /// [`Interrupted::BudgetExceeded`].
    pub max_nodes: usize,
}

impl Default for ArenaLimits {
    fn default() -> Self {
        Self {
            max_nodes: 2_000_000,
        }
    }
}

/// Per-job, lock-free, hash-consed expression DAG arena (ADR-0003).
#[derive(Debug)]
pub struct Arena {
    nodes: Vec<Node>,
    interner: FxHashMap<Node, ExprId>,
    limits: ArenaLimits,
}

impl Default for Arena {
    fn default() -> Self {
        Self::new(ArenaLimits::default())
    }
}

impl Arena {
    /// Creates an empty arena bounded by `limits`.
    pub fn new(limits: ArenaLimits) -> Self {
        Self {
            nodes: Vec::new(),
            interner: FxHashMap::default(),
            limits,
        }
    }

    /// Returns the number of unique nodes currently interned.
    #[inline]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Returns `true` if the arena holds no nodes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Returns the configured [`ArenaLimits`].
    #[inline]
    pub fn limits(&self) -> ArenaLimits {
        self.limits
    }

    /// Retrieves the [`Node`] referred to by `id`.
    #[inline]
    pub fn get(&self, id: ExprId) -> &Node {
        &self.nodes[id.index()]
    }

    /// Interns `node`, enforcing Structural Normal Form (SNF) and hash-consing deduplication.
    ///
    /// SNF does **not** sort operands, fold numbers, or combine like terms — those are explicit
    /// rewrite steps in `mathrix-simplify` so pedagogical steps are never silently lost.
    pub fn intern(&mut self, node: Node) -> Result<ExprId, Interrupted> {
        let normalized = match node {
            Node::Rational(r) => {
                if let Some(i) = r.to_integer() {
                    Node::Integer(i)
                } else {
                    Node::Rational(r)
                }
            }
            Node::Add(items) => {
                let mut flat = Vec::with_capacity(items.len());
                for id in items.iter().copied() {
                    match self.get(id) {
                        Node::Add(inner) => flat.extend_from_slice(inner),
                        _ => flat.push(id),
                    }
                }
                match flat.len() {
                    0 => Node::Integer(Integer::zero()),
                    1 => return Ok(flat[0]),
                    _ => Node::Add(flat.into_boxed_slice()),
                }
            }
            Node::Mul(items) => {
                let mut flat = Vec::with_capacity(items.len());
                for id in items.iter().copied() {
                    match self.get(id) {
                        Node::Mul(inner) => flat.extend_from_slice(inner),
                        _ => flat.push(id),
                    }
                }
                match flat.len() {
                    0 => Node::Integer(Integer::one()),
                    1 => return Ok(flat[0]),
                    _ => Node::Mul(flat.into_boxed_slice()),
                }
            }
            Node::Pow(base, exp) => {
                if matches!(self.get(exp), Node::Integer(i) if i.is_one()) {
                    return Ok(base);
                }
                Node::Pow(base, exp)
            }
            other => other,
        };

        if let Some(&existing) = self.interner.get(&normalized) {
            return Ok(existing);
        }
        if self.nodes.len() >= self.limits.max_nodes {
            return Err(Interrupted::BudgetExceeded);
        }
        let id = ExprId::from_index(self.nodes.len()).ok_or(Interrupted::BudgetExceeded)?;
        self.nodes.push(normalized.clone());
        self.interner.insert(normalized, id);
        Ok(id)
    }

    /// Convenience helper: intern an [`Integer`].
    pub fn int(&mut self, v: impl Into<Integer>) -> Result<ExprId, Interrupted> {
        self.intern(Node::Integer(v.into()))
    }

    /// Convenience helper: intern a [`Rational`] (normalized to [`Node::Integer`] if integral).
    pub fn rat(&mut self, r: Rational) -> Result<ExprId, Interrupted> {
        self.intern(Node::Rational(r))
    }

    /// Convenience helper: intern a [`SymbolId`].
    pub fn sym(&mut self, id: SymbolId) -> Result<ExprId, Interrupted> {
        self.intern(Node::Symbol(id))
    }

    /// Convenience helper: intern a [`Constant`].
    pub fn constant(&mut self, c: Constant) -> Result<ExprId, Interrupted> {
        self.intern(Node::Constant(c))
    }

    /// Convenience helper: intern an SNF-flattened sum.
    pub fn add(&mut self, terms: Vec<ExprId>) -> Result<ExprId, Interrupted> {
        self.intern(Node::Add(terms.into_boxed_slice()))
    }

    /// Convenience helper: intern an SNF-flattened product.
    pub fn mul(&mut self, factors: Vec<ExprId>) -> Result<ExprId, Interrupted> {
        self.intern(Node::Mul(factors.into_boxed_slice()))
    }

    /// Convenience helper: intern `base ^ exp` (`Pow(x, 1)` collapses to `x`).
    pub fn pow(&mut self, base: ExprId, exp: ExprId) -> Result<ExprId, Interrupted> {
        self.intern(Node::Pow(base, exp))
    }

    /// Convenience helper: intern negation `-x` as `Mul(-1, x)`.
    pub fn neg(&mut self, x: ExprId) -> Result<ExprId, Interrupted> {
        let neg_one = self.int(-1i64)?;
        self.mul(vec![neg_one, x])
    }

    /// Convenience helper: intern subtraction `a - b` as `Add(a, Mul(-1, b))`.
    pub fn sub(&mut self, a: ExprId, b: ExprId) -> Result<ExprId, Interrupted> {
        let neg_b = self.neg(b)?;
        self.add(vec![a, neg_b])
    }

    /// Convenience helper: intern division `a / b` as `Mul(a, Pow(b, -1))`.
    pub fn div(&mut self, a: ExprId, b: ExprId) -> Result<ExprId, Interrupted> {
        let neg_one = self.int(-1i64)?;
        let inv_b = self.pow(b, neg_one)?;
        self.mul(vec![a, inv_b])
    }

    /// Convenience helper: intern square root `√x` as `Pow(x, 1/2)`.
    pub fn sqrt(&mut self, x: ExprId) -> Result<ExprId, Interrupted> {
        let half = self.rat(Rational::from_i64_pair(1, 2).expect("1/2 is valid"))?;
        self.pow(x, half)
    }

    /// Convenience helper: intern a built-in function call.
    pub fn apply_builtin(
        &mut self,
        f: BuiltinFn,
        args: Vec<ExprId>,
    ) -> Result<ExprId, Interrupted> {
        self.intern(Node::Apply(Func::Builtin(f), args.into_boxed_slice()))
    }

    /// Convenience helper: intern a user function call.
    pub fn apply_user(&mut self, f: SymbolId, args: Vec<ExprId>) -> Result<ExprId, Interrupted> {
        self.intern(Node::Apply(Func::User(f), args.into_boxed_slice()))
    }

    /// Convenience helper: intern a binary relation.
    pub fn rel(&mut self, op: RelOp, lhs: ExprId, rhs: ExprId) -> Result<ExprId, Interrupted> {
        self.intern(Node::Rel(op, lhs, rhs))
    }

    /// Convenience helper: intern a dense row-major matrix (`entries.len() == rows * cols`).
    pub fn matrix(
        &mut self,
        rows: u16,
        cols: u16,
        entries: Vec<ExprId>,
    ) -> Result<ExprId, Interrupted> {
        debug_assert_eq!(entries.len(), usize::from(rows) * usize::from(cols));
        self.intern(Node::Matrix {
            rows,
            cols,
            entries: entries.into_boxed_slice(),
        })
    }

    /// Convenience helper: intern a UTF-8 string literal.
    pub fn str_lit(&mut self, s: impl Into<Box<str>>) -> Result<ExprId, Interrupted> {
        self.intern(Node::Str(s.into()))
    }

    /// Re-interns an expression rooted at `id` from `other` into `self` (DAG-preserving).
    ///
    /// Assumes both arenas share the same [`SymbolTable`].
    pub fn import(&mut self, other: &Self, id: ExprId) -> Result<ExprId, Interrupted> {
        let mut memo: FxHashMap<ExprId, ExprId> = FxHashMap::default();
        self.import_rec(other, id, &mut memo)
    }

    fn import_rec(
        &mut self,
        other: &Self,
        id: ExprId,
        memo: &mut FxHashMap<ExprId, ExprId>,
    ) -> Result<ExprId, Interrupted> {
        if let Some(&mapped) = memo.get(&id) {
            return Ok(mapped);
        }
        let mapped = match other.get(id) {
            Node::Integer(i) => self.intern(Node::Integer(i.clone()))?,
            Node::Rational(r) => self.intern(Node::Rational(r.clone()))?,
            Node::Symbol(s) => self.intern(Node::Symbol(*s))?,
            Node::Constant(c) => self.intern(Node::Constant(*c))?,
            Node::Add(items) => {
                let mut out = Vec::with_capacity(items.len());
                for &child in items {
                    out.push(self.import_rec(other, child, memo)?);
                }
                self.add(out)?
            }
            Node::Mul(items) => {
                let mut out = Vec::with_capacity(items.len());
                for &child in items {
                    out.push(self.import_rec(other, child, memo)?);
                }
                self.mul(out)?
            }
            Node::Pow(base, exp) => {
                let b = self.import_rec(other, *base, memo)?;
                let e = self.import_rec(other, *exp, memo)?;
                self.pow(b, e)?
            }
            Node::Apply(func, args) => {
                let mut out = Vec::with_capacity(args.len());
                for &arg in args {
                    out.push(self.import_rec(other, arg, memo)?);
                }
                self.intern(Node::Apply(*func, out.into_boxed_slice()))?
            }
            Node::Rel(op, lhs, rhs) => {
                let l = self.import_rec(other, *lhs, memo)?;
                let r = self.import_rec(other, *rhs, memo)?;
                self.rel(*op, l, r)?
            }
            Node::Matrix {
                rows,
                cols,
                entries,
            } => {
                let mut out = Vec::with_capacity(entries.len());
                for &entry in entries {
                    out.push(self.import_rec(other, entry, memo)?);
                }
                self.matrix(*rows, *cols, out)?
            }
            Node::Str(s) => self.str_lit(s.clone())?,
        };
        memo.insert(id, mapped);
        Ok(mapped)
    }

    /// Deterministic structural total order (Cohen §3.1 / Sprint 1 Contract §2.4).
    ///
    /// Laws guaranteed within one arena:
    /// - Reflexive: `cmp(a, a) == Equal`
    /// - Antisymmetric: `cmp(a, b) == cmp(b, a).reverse()`
    /// - Transitive: `a <= b && b <= c => a <= c`
    /// - Strict: `cmp(a, b) == Equal <=> a == b`
    ///
    /// **Determinism:** depends solely on node structure, exact numeric values, and UTF-8
    /// symbol/function names — never on `ExprId`, `SymbolId`, pointer addresses, or hash seeds.
    pub fn cmp(&self, syms: &SymbolTable, a: ExprId, b: ExprId) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        let na = self.get(a);
        let nb = self.get(b);

        // Numbers form a single rank class compared by exact mathematical value.
        if let (Some(qa), Some(qb)) = (node_as_rational(na), node_as_rational(nb)) {
            return qa.cmp(&qb);
        }

        let ra = node_kind_rank(na);
        let rb = node_kind_rank(nb);
        if ra != rb {
            return ra.cmp(&rb);
        }

        match (na, nb) {
            (Node::Constant(ca), Node::Constant(cb)) => ca.rank().cmp(&cb.rank()),
            (Node::Symbol(sa), Node::Symbol(sb)) => syms.name(*sa).cmp(syms.name(*sb)),
            (Node::Add(xs), Node::Add(ys)) | (Node::Mul(xs), Node::Mul(ys)) => {
                cmp_slice_rev(self, syms, xs, ys)
            }
            (Node::Pow(ba, ea), Node::Pow(bb, eb)) => self
                .cmp(syms, *ba, *bb)
                .then_with(|| self.cmp(syms, *ea, *eb)),
            (Node::Apply(fa, aa), Node::Apply(fb, ab)) => {
                cmp_func(syms, *fa, *fb).then_with(|| cmp_slice_fwd(self, syms, aa, ab))
            }
            (Node::Rel(oa, la, ra_id), Node::Rel(ob, lb, rb_id)) => oa
                .rank()
                .cmp(&ob.rank())
                .then_with(|| self.cmp(syms, *la, *lb))
                .then_with(|| self.cmp(syms, *ra_id, *rb_id)),
            (
                Node::Matrix {
                    rows: ra_rows,
                    cols: ra_cols,
                    entries: ea,
                },
                Node::Matrix {
                    rows: rb_rows,
                    cols: rb_cols,
                    entries: eb,
                },
            ) => ra_rows
                .cmp(rb_rows)
                .then_with(|| ra_cols.cmp(rb_cols))
                .then_with(|| cmp_slice_fwd(self, syms, ea, eb)),
            (Node::Str(sa), Node::Str(sb)) => sa.cmp(sb),
            // Numbers were already handled above; different variants have different kind ranks.
            _ => unreachable!("same kind rank implies matching variant"),
        }
    }

    /// Collects all distinct [`SymbolId`]s occurring in `id`, sorted deterministically by UTF-8 name.
    pub fn free_symbols(&self, syms: &SymbolTable, id: ExprId) -> Vec<SymbolId> {
        let mut seen = Vec::new();
        let mut visited: FxHashSet<ExprId> = FxHashSet::default();
        self.collect_symbols(id, &mut visited, &mut seen);
        seen.sort_by(|&a, &b| syms.name(a).cmp(syms.name(b)));
        seen.dedup();
        seen
    }

    fn collect_symbols(
        &self,
        id: ExprId,
        visited: &mut FxHashSet<ExprId>,
        out: &mut Vec<SymbolId>,
    ) {
        if !visited.insert(id) {
            return;
        }
        match self.get(id) {
            Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => {}
            Node::Symbol(s) => out.push(*s),
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
                for &child in xs {
                    self.collect_symbols(child, visited, out);
                }
            }
            Node::Matrix { entries, .. } => {
                for &child in entries {
                    self.collect_symbols(child, visited, out);
                }
            }
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                self.collect_symbols(*a, visited, out);
                self.collect_symbols(*b, visited, out);
            }
        }
    }
}

/// Converts numeric nodes to an exact [`Rational`] for unified value comparison.
/// Because SNF guarantees `Rational` never has denominator 1, two distinct numeric nodes can
/// never represent the same rational value, preserving `cmp(a, b) == Equal <=> a == b`.
fn node_as_rational(n: &Node) -> Option<Rational> {
    match n {
        Node::Integer(i) => Some(Rational::from_integer(i.clone())),
        Node::Rational(r) => Some(r.clone()),
        _ => None,
    }
}

/// Primary variant rank order:
/// `Number(0) < Constant(1) < Symbol(2) < Pow(3) < Mul(4) < Add(5) < Apply(6) < Rel(7)`.
const fn node_kind_rank(n: &Node) -> u8 {
    match n {
        Node::Integer(_) | Node::Rational(_) => 0,
        Node::Constant(_) => 1,
        Node::Symbol(_) => 2,
        Node::Pow(_, _) => 3,
        Node::Mul(_) => 4,
        Node::Add(_) => 5,
        Node::Apply(_, _) => 6,
        Node::Rel(_, _, _) => 7,
        Node::Matrix { .. } => 8,
        Node::Str(_) => 9,
    }
}

/// Compares slices from the last operand backwards (Cohen O-3/O-4); if all overlapping trailing
/// elements are equal, the **shorter** slice is smaller (Contract v1.1 §2.4).
fn cmp_slice_rev(arena: &Arena, syms: &SymbolTable, a: &[ExprId], b: &[ExprId]) -> Ordering {
    let mut ia = a.len();
    let mut ib = b.len();
    while ia > 0 && ib > 0 {
        ia -= 1;
        ib -= 1;
        let ord = arena.cmp(syms, a[ia], b[ib]);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Lexicographic forward comparison for function argument lists.
fn cmp_slice_fwd(arena: &Arena, syms: &SymbolTable, a: &[ExprId], b: &[ExprId]) -> Ordering {
    for (&xa, &xb) in a.iter().zip(b.iter()) {
        let ord = arena.cmp(syms, xa, xb);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Compares function heads by UTF-8 name first, breaking ties between builtin vs. user
/// (and `Log10` vs. `LogBase`, which share the name `"log"`).
fn cmp_func(syms: &SymbolTable, a: Func, b: Func) -> Ordering {
    let name_a = match a {
        Func::Builtin(bf) => bf.code_name(),
        Func::User(s) => syms.name(s),
    };
    let name_b = match b {
        Func::Builtin(bf) => bf.code_name(),
        Func::User(s) => syms.name(s),
    };
    name_a.cmp(name_b).then_with(|| {
        let tag = |f: Func| match f {
            Func::Builtin(BuiltinFn::Log10) => 0u8,
            Func::Builtin(BuiltinFn::LogBase) => 1u8,
            Func::Builtin(_) => 2u8,
            Func::User(_) => 3u8,
        };
        tag(a).cmp(&tag(b))
    })
}
