#![forbid(unsafe_code)]

//! Declarative, zero-linker-magic `OpSpec` & `PropSpec` mathematical operation registry for
//! MathRix (`GPL-3.0-or-later`, `03-core-engine.md` §4).
//!
//! Every implemented and planned operation declares:
//! - stable canonical `id`, bilingual EN/TR display names and descriptions,
//! - canonical signature, category, curriculum course slugs (`05-curriculum-map.md`),
//! - implementation status (`Implemented` vs. `Planned`),
//! - executable `golden_examples` verified directly against `mathrix-worker` in integration tests.

/// High-level mathematical domain category for an [`OpSpec`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum OpCategory {
    /// Core arithmetic, simplification, expansion, powers, and radicals.
    Algebra,
    /// Trigonometric, inverse trig, hyperbolic, and logarithmic/exponential functions.
    Elementary,
    /// Differentiation, integration, limits, and polar geometry slopes.
    Calculus,
    /// Exact equation solving.
    Equations,
    /// Number theory, primality, factorization, and modular cryptography.
    NumberTheory,
    /// Combinatorics and counting.
    Combinatorics,
    /// Exact rational & numerical linear algebra.
    LinearAlgebra,
    /// Symbolic and numerical ordinary differential equations.
    DifferentialEquations,
    /// SI physical units and dimensional analysis.
    Units,
    /// Planned proof, geometry, and algebraic number extensions (`v0.2–v0.6+`).
    FutureExtensions,
}

/// Implementation maturity of a registered operation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum OpStatus {
    /// Implemented and verified against `mathrix-worker` golden tests.
    Implemented,
    /// Scheduled in `docs/ROADMAP.md` (`v0.2–v0.6+`).
    Planned,
}

/// A deterministic golden test case attached to an [`OpSpec`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GoldenExample {
    /// Canonical dot-decimal input expression (Radian + Real defaults).
    pub input: &'static str,
    /// Substring required to appear in the exact canonical output from `mathrix-worker`.
    pub expected_exact_contains: &'static str,
}

/// Declarative specification of a mathematical operation in MathRix.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct OpSpec {
    /// Stable lowercase identifier (e.g. `"integrate"`, `"dsolve"`, `"det"`).
    pub id: &'static str,
    /// English display title.
    pub name_en: &'static str,
    /// Turkish display title.
    pub name_tr: &'static str,
    /// Canonical call signature.
    pub signature: &'static str,
    /// Mathematical domain category.
    pub category: OpCategory,
    /// Implementation status (`Implemented` or `Planned`).
    pub status: OpStatus,
    /// Undergraduate curriculum course slugs (`05-curriculum-map.md`).
    pub course_slugs: &'static [&'static str],
    /// Concise English description.
    pub description_en: &'static str,
    /// Concise Turkish description.
    pub description_tr: &'static str,
    /// Mathematical property IDs satisfied by this operation (references [`PROP_SPECS`]).
    pub properties: &'static [&'static str],
    /// Executable golden examples verified by integration tests.
    pub golden_examples: &'static [GoldenExample],
}

/// Declarative specification of an algebraic or analytic mathematical property.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PropSpec {
    /// Stable identifier (e.g. `"commutative"`, `"odd"`, `"linear"`).
    pub id: &'static str,
    /// English property name.
    pub name_en: &'static str,
    /// Turkish property name.
    pub name_tr: &'static str,
    /// Symbolic mathematical law.
    pub law: &'static str,
    /// Short explanation in English.
    pub description_en: &'static str,
    /// Short explanation in Turkish.
    pub description_tr: &'static str,
}

/// Canonical catalog of mathematical properties referenced by [`OP_SPECS`].
pub const PROP_SPECS: &[PropSpec] = &[
    PropSpec {
        id: "commutative",
        name_en: "Commutative",
        name_tr: "Değişmeli",
        law: "f(a, b) = f(b, a)",
        description_en: "Result is invariant under swapping arguments.",
        description_tr: "Argümanların sırası değiştiğinde sonuç değişmez.",
    },
    PropSpec {
        id: "associative",
        name_en: "Associative",
        name_tr: "Birleşmeli",
        law: "f(f(a, b), c) = f(a, f(b, c))",
        description_en: "Grouping of repeated applications does not change the result.",
        description_tr: "Ardışık uygulamaların parantezlenme biçimi sonucu değiştirmez.",
    },
    PropSpec {
        id: "linear",
        name_en: "Linear Operator",
        name_tr: "Doğrusal Operatör",
        law: "L(a*f + b*g) = a*L(f) + b*L(g)",
        description_en: "Preserves sums and constant scalar multiples.",
        description_tr: "Toplamları ve sabit skaler katlarını korur.",
    },
    PropSpec {
        id: "odd",
        name_en: "Odd Function",
        name_tr: "Tek Fonksiyon",
        law: "f(-x) = -f(x)",
        description_en: "Symmetric about the origin.",
        description_tr: "Orijine göre simetriktir.",
    },
    PropSpec {
        id: "even",
        name_en: "Even Function",
        name_tr: "Çift Fonksiyon",
        law: "f(-x) = f(x)",
        description_en: "Symmetric about the vertical axis.",
        description_tr: "Dikey eksene göre simetriktir.",
    },
    PropSpec {
        id: "periodic",
        name_en: "Periodic",
        name_tr: "Periyodik",
        law: "f(x + T) = f(x)",
        description_en: "Repeats values at a fixed fundamental period T.",
        description_tr: "Belirli bir temel T periyoduyla değerlerini tekrarlar.",
    },
    PropSpec {
        id: "multiplicative",
        name_en: "Multiplicative",
        name_tr: "Çarpımsal",
        law: "f(a*b) = f(a)*f(b)",
        description_en: "Distributes over products (on coprime integers for arithmetic functions).",
        description_tr: "Çarpımlar üzerine dağılır (aritmetik fonksiyonlarda aralarında asal sayılar için).",
    },
    PropSpec {
        id: "involution",
        name_en: "Involution",
        name_tr: "Kendisinin Tersi (İnvolüsyon)",
        law: "f(f(x)) = x",
        description_en: "Applying the operation twice restores the original input.",
        description_tr: "İşlemi iki kez uygulamak başlangıç değerini geri verir.",
    },
    PropSpec {
        id: "dimension_preserving",
        name_en: "Dimensionally Sound",
        name_tr: "Boyutsal Tutarlı",
        law: "dim(in) = dim(out)",
        description_en: "Rejects physically incompatible unit dimensions.",
        description_tr: "Fiziksel olarak uyumsuz birim boyutlarını reddeder.",
    },
];

/// Complete declarative catalog of MathRix mathematical operations (`v0.1–v0.6+`).
pub const OP_SPECS: &[OpSpec] = &[
    // --- Algebra ---
    OpSpec {
        id: "simplify",
        name_en: "Simplify",
        name_tr: "Sadeleştir",
        signature: "simplify(expr)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-1", "computer-mathematics"],
        description_en: "Applies deterministic canonical simplification, radical extraction, and denesting.",
        description_tr: "Belirlenimci kanonik sadeleştirme, kök dışına çıkarma ve iç içe kök çözme uygular.",
        properties: &[],
        golden_examples: &[
            GoldenExample {
                input: "sqrt(8) + 2",
                expected_exact_contains: "2*sqrt(2)",
            },
            GoldenExample {
                input: "sqrt(3 + 2*sqrt(2))",
                expected_exact_contains: "sqrt(2)",
            },
        ],
    },
    OpSpec {
        id: "expand",
        name_en: "Expand",
        name_tr: "Açılım",
        signature: "expand(expr)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-1", "abstract-algebra-1"],
        description_en: "Expands algebraic products and integer powers into polynomial sum form.",
        description_tr: "Cebirsel çarpımları ve tam sayı kuvvetlerini polinom toplamına açar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "expand((x + 1)^3)",
            expected_exact_contains: "x^3",
        }],
    },
    // --- Elementary ---
    OpSpec {
        id: "sin",
        name_en: "Sine",
        name_tr: "Sinüs",
        signature: "sin(x)",
        category: OpCategory::Elementary,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-1", "analytic-geometry"],
        description_en: "Exact special-angle table on the π/12 grid plus verified ball evaluation.",
        description_tr: "π/12 ızgarasında tam özel açı değerleri ve kanıtlı aralık hesabı.",
        properties: &["odd", "periodic"],
        golden_examples: &[GoldenExample {
            input: "sin(pi/6)",
            expected_exact_contains: "1/2",
        }],
    },
    OpSpec {
        id: "cos",
        name_en: "Cosine",
        name_tr: "Kosinüs",
        signature: "cos(x)",
        category: OpCategory::Elementary,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-1", "analytic-geometry"],
        description_en: "Exact cosine on special angles plus arbitrary-precision ball evaluation.",
        description_tr: "Özel açılarda tam kosinüs ve keyfi hassasiyetli aralık hesabı.",
        properties: &["even", "periodic"],
        golden_examples: &[GoldenExample {
            input: "cos(pi/3)",
            expected_exact_contains: "1/2",
        }],
    },
    OpSpec {
        id: "exp",
        name_en: "Exponential",
        name_tr: "Üstel Fonksiyon",
        signature: "exp(x)",
        category: OpCategory::Elementary,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-1", "ode"],
        description_en: "Natural exponential e^x with exact algebraic simplification and ball arithmetic.",
        description_tr: "Doğal üstel e^x fonksiyonu; tam cebirsel sadeleştirme ve aralık hesabı.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "exp(0)",
            expected_exact_contains: "1",
        }],
    },
    OpSpec {
        id: "ln",
        name_en: "Natural Logarithm",
        name_tr: "Doğal Logaritma",
        signature: "ln(x)",
        category: OpCategory::Elementary,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-1", "analysis-2"],
        description_en: "Base-e logarithm with real/complex domain awareness.",
        description_tr: "e tabanlı doğal logaritma; reel ve karmaşık tanım kümesi duyarlı.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "ln(e^3)",
            expected_exact_contains: "3",
        }],
    },
    // --- Calculus ---
    OpSpec {
        id: "diff",
        name_en: "Derivative",
        name_tr: "Türev",
        signature: "diff(expr, var[, order])",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-2", "analysis-4"],
        description_en: "Rule-based symbolic differentiation of arbitrary order with EN/TR step traces.",
        description_tr: "Kural tabanlı, keyfi mertebede sembolik türev ve EN/TR adım izleri.",
        properties: &["linear"],
        golden_examples: &[
            GoldenExample {
                input: "diff(x^3 + sin(x), x)",
                expected_exact_contains: "3*x^2",
            },
            GoldenExample {
                input: "diff(exp(2*x), x, 2)",
                expected_exact_contains: "4*exp(2*x)",
            },
        ],
    },
    OpSpec {
        id: "integrate",
        name_en: "Integral",
        name_tr: "İntegral",
        signature: "integrate(expr, var[, a, b])",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-2", "analysis-3", "integral-calculus"],
        description_en: "Symbolic indefinite, definite, and improper integration with interior pole verification.",
        description_tr: "Sembolik belirsiz, belirli ve genelleştirilmiş integral; iç kutup doğrulamalı.",
        properties: &["linear"],
        golden_examples: &[
            GoldenExample {
                input: "integrate(cos(x), x)",
                expected_exact_contains: "sin(x)",
            },
            GoldenExample {
                input: "integrate(1/(1 + x^2), x, 0, inf)",
                expected_exact_contains: "pi",
            },
        ],
    },
    OpSpec {
        id: "limit",
        name_en: "Limit",
        name_tr: "Limit",
        signature: "limit(expr, var, point[, dir])",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-1", "advanced-analysis"],
        description_en: "Two-sided, one-sided, and infinite limits handling all 7 indeterminate forms.",
        description_tr: "İki yönlü, tek yönlü ve sonsuz limitler; 7 belirsizlik formunun tamamı.",
        properties: &["linear"],
        golden_examples: &[
            GoldenExample {
                input: "limit(sin(x)/x, x, 0)",
                expected_exact_contains: "1",
            },
            GoldenExample {
                input: "limit((1 + 1/x)^x, x, inf)",
                expected_exact_contains: "e",
            },
        ],
    },
    OpSpec {
        id: "polar_slope",
        name_en: "Polar Tangent Slope",
        name_tr: "Kutupsal Teğet Eğimi",
        signature: "polar_slope(r_expr, theta)",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["analytic-geometry", "differential-geometry"],
        description_en: "Computes exact dy/dx along a polar curve r = r(θ).",
        description_tr: "r = r(θ) kutupsal eğrisi boyunca tam dy/dx teğet eğimini hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "polar_slope(1 + cos(theta), theta)",
            expected_exact_contains: "cos(",
        }],
    },
    // --- Equations ---
    OpSpec {
        id: "solve",
        name_en: "Equation Solver",
        name_tr: "Denklem Çözücü",
        signature: "solve(eq, var)",
        category: OpCategory::Equations,
        status: OpStatus::Implemented,
        course_slugs: &["analysis-1", "complex-analysis"],
        description_en: "Exact linear, quadratic, factored, rational, radical, and absolute-value equation solver with extraneous checks.",
        description_tr: "Doğrusal, ikinci derece, rasyonel, köklü ve mutlak değerli denklem çözücü; yabancı kök denetimli.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "solve(x^2 - 5*x + 6 = 0, x)",
            expected_exact_contains: "2",
        }],
    },
    // --- Combinatorics ---
    OpSpec {
        id: "comb",
        name_en: "Combinations",
        name_tr: "Kombinasyon",
        signature: "comb(n, k)",
        category: OpCategory::Combinatorics,
        status: OpStatus::Implemented,
        course_slugs: &["foundations-logic", "probability-theory"],
        description_en: "Exact OOM-guarded binomial coefficient C(n, k).",
        description_tr: "Bellek korumalı tam binom katsayısı C(n, k).",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "comb(10, 4)",
            expected_exact_contains: "210",
        }],
    },
    OpSpec {
        id: "perm",
        name_en: "Permutations",
        name_tr: "Permütasyon",
        signature: "perm(n, k)",
        category: OpCategory::Combinatorics,
        status: OpStatus::Implemented,
        course_slugs: &["probability-theory"],
        description_en: "Exact ordered k-permutation P(n, k) = n! / (n - k)!.",
        description_tr: "Tam sıralı k-permütasyon P(n, k) = n! / (n - k)!.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "perm(6, 3)",
            expected_exact_contains: "120",
        }],
    },
    // --- Number Theory ---
    OpSpec {
        id: "isprime",
        name_en: "Primality Test",
        name_tr: "Asallık Testi",
        signature: "isprime(n)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["number-theory", "cryptography"],
        description_en: "Deterministic 64-bit Miller–Rabin and arbitrary-precision Baillie–PSW primality test.",
        description_tr: "64-bit deterministik Miller–Rabin ve keyfi hassasiyetli Baillie–PSW asallık testi.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "isprime(97)",
            expected_exact_contains: "true",
        }],
    },
    OpSpec {
        id: "factor",
        name_en: "Integer Factorization",
        name_tr: "Asal Çarpanlara Ayırma",
        signature: "factor(n)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["number-theory", "cryptography"],
        description_en: "Exact prime factorization via trial division and Brent–Pollard Rho.",
        description_tr: "Deneme bölmesi ve Brent–Pollard Rho ile tam asal çarpanlara ayırma.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "factor(1729)",
            expected_exact_contains: "19",
        }],
    },
    OpSpec {
        id: "gcd",
        name_en: "Greatest Common Divisor",
        name_tr: "En Büyük Ortak Bölen (EBOB)",
        signature: "gcd(a, b, ...)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["number-theory"],
        description_en: "Arbitrary-precision Euclidean GCD across two or more integers.",
        description_tr: "İki veya daha fazla tam sayı için keyfi hassasiyetli Öklid EBOB.",
        properties: &["commutative", "associative"],
        golden_examples: &[GoldenExample {
            input: "gcd(84, 30)",
            expected_exact_contains: "6",
        }],
    },
    OpSpec {
        id: "modpow",
        name_en: "Modular Exponentiation",
        name_tr: "Modüler Üs Alma",
        signature: "modpow(base, exp, m)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["number-theory", "cryptography"],
        description_en: "Fast binary modular exponentiation supporting 2048-bit+ RSA exponents.",
        description_tr: "2048-bit+ RSA üslerini destekleyen hızlı ikili modüler üs alma.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "modpow(2, 10, 1000)",
            expected_exact_contains: "24",
        }],
    },
    OpSpec {
        id: "totient",
        name_en: "Euler Totient",
        name_tr: "Euler Totient Fonksiyonu",
        signature: "totient(n)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["number-theory", "cryptography"],
        description_en: "Counts positive integers up to n coprime to n.",
        description_tr: "n'e kadar n ile aralarında asal pozitif tam sayı adedini hesaplar.",
        properties: &["multiplicative"],
        golden_examples: &[GoldenExample {
            input: "totient(36)",
            expected_exact_contains: "12",
        }],
    },
    OpSpec {
        id: "crt",
        name_en: "Chinese Remainder Theorem",
        name_tr: "Çin Kalan Teoremi",
        signature: "crt(a1, m1, a2, m2)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["number-theory", "cryptography"],
        description_en: "Solves simultaneous congruences x ≡ a1 (mod m1), x ≡ a2 (mod m2).",
        description_tr: "Eşzamanlı x ≡ a1 (mod m1), x ≡ a2 (mod m2) kongrüans sistemini çözer.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "crt(2, 3, 3, 5)",
            expected_exact_contains: "8",
        }],
    },
    // --- Linear Algebra ---
    OpSpec {
        id: "det",
        name_en: "Matrix Determinant",
        name_tr: "Matris Determinantı",
        signature: "det(A)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["linear-algebra"],
        description_en: "Exact rational determinant via fraction-free Gaussian elimination.",
        description_tr: "Tam rasyonel determinant hesabı (sıfır yuvarlama hatası).",
        properties: &["multiplicative"],
        golden_examples: &[GoldenExample {
            input: "det([[1, 2], [3, 4]])",
            expected_exact_contains: "-2",
        }],
    },
    OpSpec {
        id: "inv",
        name_en: "Matrix Inverse",
        name_tr: "Matris Tersi",
        signature: "inv(A)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["linear-algebra"],
        description_en: "Exact rational matrix inverse via Gauss–Jordan elimination on [A | I].",
        description_tr: "[A | I] üzerinde Gauss–Jordan elemesiyle tam rasyonel matris tersi.",
        properties: &["involution"],
        golden_examples: &[GoldenExample {
            input: "inv([[1, 2], [3, 4]])",
            expected_exact_contains: "3/2",
        }],
    },
    OpSpec {
        id: "rref",
        name_en: "Reduced Row Echelon Form",
        name_tr: "İndirgenmiş Satır Basamak Formu",
        signature: "rref(A)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["linear-algebra"],
        description_en: "Computes exact rational RREF of any rectangular matrix.",
        description_tr: "Herhangi bir dikdörtgen matrisin tam rasyonel RREF biçimini üretir.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "rref([[1, 2], [3, 4]])",
            expected_exact_contains: "[[1, 0], [0, 1]]",
        }],
    },
    OpSpec {
        id: "eig",
        name_en: "Eigenvalues",
        name_tr: "Özdeğerler",
        signature: "eig(A)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["linear-algebra", "ode"],
        description_en: "Exact 2×2 algebraic eigenvalues and Francis QR eigenvalues for general n×n matrices.",
        description_tr: "2×2 matrislerde tam cebirsel, n×n matrislerde Francis QR özdeğerleri.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "eig([[2, 1], [1, 2]])",
            expected_exact_contains: "3",
        }],
    },
    OpSpec {
        id: "transpose",
        name_en: "Matrix Transpose",
        name_tr: "Matris Transpozu",
        signature: "transpose(A)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["linear-algebra"],
        description_en: "Swaps matrix rows and columns.",
        description_tr: "Matrisin satır ve sütunlarını yer değiştirir.",
        properties: &["involution"],
        golden_examples: &[GoldenExample {
            input: "transpose([[1, 2], [3, 4]])",
            expected_exact_contains: "[[1, 3], [2, 4]]",
        }],
    },
    // --- Differential Equations (Sprint 10) ---
    OpSpec {
        id: "dsolve",
        name_en: "Symbolic ODE Solver",
        name_tr: "Sembolik ODE Çözücü",
        signature: "dsolve(eq, y, x[, ic1[, ic2]])",
        category: OpCategory::DifferentialEquations,
        status: OpStatus::Implemented,
        course_slugs: &["ode", "scientific-computing-python"],
        description_en: "Solves 1st-order separable/logistic/linear and 2nd-order constant-coefficient ODEs with IVPs.",
        description_tr: "1. mertebe ayrılabilir/lojistik/doğrusal ve 2. mertebe sabit katsayılı ODE'leri IVP ile çözer.",
        properties: &[],
        golden_examples: &[
            GoldenExample {
                input: "dsolve(y'' + y = 0, y, x)",
                expected_exact_contains: "cos(x)",
            },
            GoldenExample {
                input: "dsolve(y' = -3*y, y, x, y(0) = 5)",
                expected_exact_contains: "5*exp(-(3*x))",
            },
        ],
    },
    OpSpec {
        id: "rk45",
        name_en: "Dormand–Prince RK45",
        name_tr: "Dormand–Prince RK45",
        signature: "rk45(rhs, x, y, x0, y0, x1)",
        category: OpCategory::DifferentialEquations,
        status: OpStatus::Implemented,
        course_slugs: &["ode", "scientific-computing-python"],
        description_en: "Adaptive 5(4) FSAL Runge–Kutta numerical ODE integrator reusable in flight/rocket sims.",
        description_tr: "Roket ve yörünge simülasyonlarında doğrudan kullanılabilen uyarlamalı 5(4) RK45 çözücü.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "rk45(y*(1 - y), x, y, 0, 1/3, 2)",
            expected_exact_contains: "5000000000",
        }],
    },
    // --- SI Units ---
    OpSpec {
        id: "convert",
        name_en: "SI Unit Conversion",
        name_tr: "SI Birim Dönüştürme",
        signature: "convert(val, \"from\", \"to\")",
        category: OpCategory::Units,
        status: OpStatus::Implemented,
        course_slugs: &["scientific-computing-python"],
        description_en: "Exact 7-dimensional 2019-SI unit conversion and dimensional analysis.",
        description_tr: "7 boyutlu 2019 SI birim dönüşümü ve boyutsal analiz.",
        properties: &["dimension_preserving"],
        golden_examples: &[GoldenExample {
            input: "convert(100, \"km/h\", \"m/s\")",
            expected_exact_contains: "250/9",
        }],
    },
    // --- Sprint 12: FLINT Bridge, GPU/Monte Carlo, Numerical Analysis, LP/ILP, Finance ---
    OpSpec {
        id: "flint_status",
        name_en: "FLINT 3 Bridge Status",
        name_tr: "FLINT 3 Köprü Durumu",
        signature: "flint_status()",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["number-theory", "scientific-computing-python"],
        description_en: "Reports optional dynamic FLINT 3 / Arb bridge availability and pure-Rust dashu/Ball fallback.",
        description_tr: "İsteğe bağlı dinamik FLINT 3 / Arb köprüsü durumunu ve saf Rust dashu/Ball yedeğini raporlar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "flint_status()",
            expected_exact_contains: "FLINT",
        }],
    },
    OpSpec {
        id: "mc_integrate",
        name_en: "Deterministic Monte Carlo Integral",
        name_tr: "Deterministik Monte Carlo İntegrali",
        signature: "mc_integrate(expr, var, a, b[, samples[, seed]])",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["probability-theory", "scientific-computing-python"],
        description_en: "Xoshiro256++ seeded deterministic Monte Carlo numerical integration returning estimate and std error.",
        description_tr: "Xoshiro256++ tohumlu deterministik Monte Carlo integrali; kestirim ve standart hata döndürür.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "mc_integrate(x^2, x, 0, 1, 20000, 42)",
            expected_exact_contains: "list(",
        }],
    },
    OpSpec {
        id: "root_bisect",
        name_en: "Bisection Root Finder",
        name_tr: "İkiye Bölme Kök Bulucu",
        signature: "root_bisect(expr, var, a, b[, tol])",
        category: OpCategory::Equations,
        status: OpStatus::Implemented,
        course_slugs: &["numerical-analysis"],
        description_en: "Guaranteed bracketed bisection root finder on [a, b] with sign-change validation.",
        description_tr: "[a, b] aralığında işaret değişimi doğrulamalı ikiye bölme kök bulucu.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "root_bisect(x^2 - 2, x, 1, 2)",
            expected_exact_contains: "1.4142135",
        }],
    },
    OpSpec {
        id: "root_newton",
        name_en: "Newton–Raphson Root Finder",
        name_tr: "Newton–Raphson Kök Bulucu",
        signature: "root_newton(expr, var, x0[, tol])",
        category: OpCategory::Equations,
        status: OpStatus::Implemented,
        course_slugs: &["numerical-analysis"],
        description_en: "Quadratically convergent Newton–Raphson root finder using exact symbolic differentiation.",
        description_tr: "Tam sembolik türev kullanan ikinci dereceden yakınsak Newton–Raphson kök bulucu.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "root_newton(x^2 - 2, x, 1.5)",
            expected_exact_contains: "1.4142135",
        }],
    },
    OpSpec {
        id: "root_secant",
        name_en: "Secant Root Finder",
        name_tr: "Kiriş (Secant) Kök Bulucu",
        signature: "root_secant(expr, var, x0, x1[, tol])",
        category: OpCategory::Equations,
        status: OpStatus::Implemented,
        course_slugs: &["numerical-analysis"],
        description_en: "Derivative-free superlinear secant method from two initial guesses.",
        description_tr: "Türevsiz süper-doğrusal kiriş yöntemiyle sayısal kök bulucu.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "root_secant(x^2 - 2, x, 1, 2)",
            expected_exact_contains: "1.4142135",
        }],
    },
    OpSpec {
        id: "fixed_point",
        name_en: "Fixed-Point Iteration",
        name_tr: "Sabit Nokta Yinelemesi",
        signature: "fixed_point(g, var, x0[, tol])",
        category: OpCategory::Equations,
        status: OpStatus::Implemented,
        course_slugs: &["numerical-analysis"],
        description_en: "Computes fixed point x = g(x) with divergence guards.",
        description_tr: "Iraksama korumalı x = g(x) sabit nokta yinelemesi.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "fixed_point(cos(x), x, 0.5)",
            expected_exact_contains: "0.739085",
        }],
    },
    OpSpec {
        id: "interp_lagrange",
        name_en: "Exact Lagrange Interpolation",
        name_tr: "Tam Lagrange İnterpolasyonu",
        signature: "interp_lagrange(xs, ys[, x])",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["numerical-analysis"],
        description_en: "Constructs the exact rational Lagrange interpolating polynomial passing through (x_i, y_i).",
        description_tr: "(x_i, y_i) noktalarından geçen tam rasyonel Lagrange interpolasyon polinomunu üretir.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "interp_lagrange([0, 1, 2], [1, 2, 5], x)",
            expected_exact_contains: "x^2",
        }],
    },
    OpSpec {
        id: "quad_simpson",
        name_en: "Composite Simpson Quadrature",
        name_tr: "Bileşik Simpson İntegrasyonu",
        signature: "quad_simpson(expr, var, a, b[, n])",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["numerical-analysis"],
        description_en: "Fourth-order composite Simpson's 1/3 numerical quadrature with Richardson error estimate.",
        description_tr: "Richardson hata kestirimli dördüncü mertebe bileşik Simpson 1/3 sayısal integrali.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "quad_simpson(x^3, x, 0, 2, 20)",
            expected_exact_contains: "4",
        }],
    },
    OpSpec {
        id: "quad_gauss",
        name_en: "Gauss–Legendre Quadrature",
        name_tr: "Gauss–Legendre İntegrasyonu",
        signature: "quad_gauss(expr, var, a, b[, order])",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["numerical-analysis"],
        description_en: "High-accuracy Gauss–Legendre quadrature (exact for polynomials up to degree 2n-1).",
        description_tr: "2n-1 dereceye kadar polinomlar için tam Gauss–Legendre sayısal integrali.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "quad_gauss(x^4, x, 0, 1, 3)",
            expected_exact_contains: "1/5",
        }],
    },
    OpSpec {
        id: "lp_solve",
        name_en: "Exact Rational Linear Programming",
        name_tr: "Tam Rasyonel Doğrusal Programlama",
        signature: "lp_solve(c, A, b)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["linear-programming", "convex-analysis"],
        description_en: "Exact Q 2-Phase Simplex LP maximizing c^T x s.t. A x <= b, x >= 0 with dual shadow prices.",
        description_tr: "Sıfır kayan nokta hatalı tam Q 2-Fazlı Simplex LP çözücü ve dual gölge fiyatları.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "lp_solve([3, 5], [[1, 0], [0, 2], [3, 2]], [4, 12, 18])",
            expected_exact_contains: "36",
        }],
    },
    OpSpec {
        id: "ilp_solve",
        name_en: "Exact Integer Linear Programming",
        name_tr: "Tam Tamsayılı Doğrusal Programlama",
        signature: "ilp_solve(c, A, b)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["linear-programming"],
        description_en: "Exact rational Branch-and-Bound integer linear programming solver over Z>=0.",
        description_tr: "Z>=0 üzerinde tam rasyonel Dal-ve-Sınır tamsayılı doğrusal programlama çözücü.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "ilp_solve([1, 1], [[2, 2]], [5])",
            expected_exact_contains: "list(2,",
        }],
    },
    OpSpec {
        id: "npv",
        name_en: "Net Present Value",
        name_tr: "Net Bugünkü Değer (NPV)",
        signature: "npv(rate, cashflows)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["financial-mathematics"],
        description_en: "Computes discounted Net Present Value across discrete cashflow periods.",
        description_tr: "Nakit akış dizisinin iskonto edilmiş Net Bugünkü Değerini hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "npv(0.1, [-100, 110])",
            expected_exact_contains: "0",
        }],
    },
    OpSpec {
        id: "irr",
        name_en: "Internal Rate of Return",
        name_tr: "İç Verim Oranı (IRR)",
        signature: "irr(cashflows)",
        category: OpCategory::Equations,
        status: OpStatus::Implemented,
        course_slugs: &["financial-mathematics"],
        description_en: "Solves NPV(r, cashflows) = 0 via safeguarded Newton–bisection.",
        description_tr: "NPV(r, nakit_akışları) = 0 denklemini çözerek İç Verim Oranını bulur.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "irr([-100, 110])",
            expected_exact_contains: "1/10",
        }],
    },
    OpSpec {
        id: "amortize",
        name_en: "Loan Amortization Schedule",
        name_tr: "Kredi Amortisman Tablosu",
        signature: "amortize(principal, rate, periods)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["financial-mathematics"],
        description_en: "Computes fixed periodic payment, total interest, and total paid over an amortization schedule.",
        description_tr: "Sabit taksit, toplam faiz ve toplam geri ödeme tutarlarını hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "amortize(1200, 0, 12)",
            expected_exact_contains: "list(100, 0, 1200)",
        }],
    },
    OpSpec {
        id: "black_scholes",
        name_en: "Black–Scholes Option Pricer & Greeks",
        name_tr: "Black–Scholes Opsiyon Fiyatlama ve Greek'ler",
        signature: "black_scholes(S, K, r, sigma, T)",
        category: OpCategory::Elementary,
        status: OpStatus::Implemented,
        course_slugs: &["financial-mathematics", "stochastic-processes"],
        description_en: "Computes European Call/Put prices and analytical Greeks (Delta, Gamma, Theta, Vega).",
        description_tr: "Avrupa alım/satım opsiyon fiyatlarını ve analitik Greek'leri (Δ, Γ, Θ, Vega) hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "black_scholes(100, 100, 0.05, 0.2, 1)",
            expected_exact_contains: "list(",
        }],
    },
    // --- Sprint 12: Differential Geometry, Analytic Geometry, Complex Residues ---
    OpSpec {
        id: "frenet",
        name_en: "Frenet–Serret Frame, Curvature & Torsion",
        name_tr: "Frenet–Serret Çatısı, Eğrilik ve Burulma",
        signature: "frenet([x(t), y(t), z(t)], t)",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["differential-geometry"],
        description_en: "Computes exact symbolic curvature κ(t), torsion τ(t), and (T, N, B) Frenet triad for 3D space curves.",
        description_tr: "3B uzay eğrileri için tam sembolik eğrilik κ(t), burulma τ(t) ve (T, N, B) Frenet çatısını hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "frenet([cos(t), sin(t), t], t)",
            expected_exact_contains: "list(1/2, 1/2,",
        }],
    },
    OpSpec {
        id: "surface_curvature",
        name_en: "Surface Fundamental Forms & Curvatures",
        name_tr: "Yüzey Temel Formları ve Eğrilikler",
        signature: "surface_curvature([x, y, z], u, v)",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["differential-geometry"],
        description_en: "Computes I. Fundamental Form (E,F,G), II. Fundamental Form (L,M,N), Gaussian K, and Mean H curvature.",
        description_tr: "I. Temel Form (E,F,G), II. Temel Form (L,M,N), Gauss K ve Ortalama H eğriliklerini hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "surface_curvature([u, v, u*v], u, v)",
            expected_exact_contains: "u^2 + v^2 + 1",
        }],
    },
    OpSpec {
        id: "conic_classify",
        name_en: "Exact Conic Section Classifier",
        name_tr: "Tam Konik Kesit Sınıflandırıcı",
        signature: "conic_classify(A, B, C, D, E, F)",
        category: OpCategory::Equations,
        status: OpStatus::Implemented,
        course_slugs: &["analytic-geometry"],
        description_en: "Classifies Ax² + Bxy + Cy² + Dx + Ey + F = 0 in exact Q with discriminant and center.",
        description_tr: "Ax² + Bxy + Cy² + Dx + Ey + F = 0 koniğini tam Q üzerinde sınıflandırır ve merkezini bulur.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "conic_classify(4, 0, 9, 0, 0, -36)",
            expected_exact_contains: "ellipse",
        }],
    },
    OpSpec {
        id: "isometry_2d",
        name_en: "2D Euclidean Isometry",
        name_tr: "2B Öklid İzometrisi",
        signature: "isometry_2d(kind, params, [x, y])",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["analytic-geometry", "linear-algebra"],
        description_en: "Applies exact 2D translation, rotation, or reflection to a planar point [x, y].",
        description_tr: "[x, y] noktasına tam 2B öteleme, döndürme veya yansıma uygular.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "isometry_2d(\"rotate\", [pi/2], [1, 0])",
            expected_exact_contains: "[0, 1]",
        }],
    },
    OpSpec {
        id: "residue",
        name_en: "Complex Pole Residue",
        name_tr: "Karmaşık Kutup Kalıntısı (Residue)",
        signature: "residue(expr, z, z0)",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["complex-analysis"],
        description_en: "Computes exact complex residue Res(f, z0) for simple and higher-order isolated poles.",
        description_tr: "Basit ve yüksek mertebeli izole kutuplar için tam karmaşık kalıntı Res(f, z0) hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "residue(sin(z)/z^4, z, 0)",
            expected_exact_contains: "1/6",
        }],
    },
    // --- Sprint 12: Elliptic Curves, Cryptography & Coding Theory ---
    OpSpec {
        id: "ec_add",
        name_en: "Elliptic Curve Addition (𝔽_p)",
        name_tr: "Eliptik Eğri Toplaması (𝔽_p)",
        signature: "ec_add(p, a, b, x1, y1, x2, y2)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["cryptography", "number-theory"],
        description_en: "Exact group-law point addition and tangent doubling on y² ≡ x³ + ax + b (mod p).",
        description_tr: "y² ≡ x³ + ax + b (mod p) eliptik eğrisi üzerinde tam grup yasası nokta toplaması.",
        properties: &["commutative", "associative"],
        golden_examples: &[GoldenExample {
            input: "ec_add(17, 2, 2, 5, 1, 5, 1)",
            expected_exact_contains: "[6, 3]",
        }],
    },
    OpSpec {
        id: "ec_mul",
        name_en: "Elliptic Curve Scalar Multiplication",
        name_tr: "Eliptik Eğri Skaler Çarpması",
        signature: "ec_mul(p, a, b, k, x, y)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["cryptography"],
        description_en: "Binary double-and-add scalar multiplication [k]P on E(𝔽_p).",
        description_tr: "E(𝔽_p) üzerinde ikili double-and-add skaler çarpma [k]P.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "ec_mul(17, 2, 2, 19, 5, 1)",
            expected_exact_contains: "inf",
        }],
    },
    OpSpec {
        id: "ec_points",
        name_en: "Elliptic Curve Group Order & Lattice",
        name_tr: "Eliptik Eğri Noktaları ve Grup Mertebesi",
        signature: "ec_points(p, a, b)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["cryptography", "number-theory"],
        description_en: "Enumerates affine points of y² ≡ x³ + ax + b (mod p) and total group order #E(𝔽_p).",
        description_tr: "y² ≡ x³ + ax + b (mod p) afin noktalarını ve toplam #E(𝔽_p) grup mertebesini hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "ec_points(17, 2, 2)",
            expected_exact_contains: "list(19,",
        }],
    },
    OpSpec {
        id: "dh_exchange",
        name_en: "Diffie–Hellman Key Exchange",
        name_tr: "Diffie–Hellman Anahtar Değişimi",
        signature: "dh_exchange(p, g, a, b)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["cryptography"],
        description_en: "Computes public keys A=g^a, B=g^b and shared secret g^(ab) mod p.",
        description_tr: "Açık anahtarlar A=g^a, B=g^b ve ortak gizli anahtar g^(ab) mod p hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "dh_exchange(23, 5, 6, 15)",
            expected_exact_contains: "list(8, 19, 2)",
        }],
    },
    OpSpec {
        id: "aes_sbox",
        name_en: "AES SubBytes S-Box",
        name_tr: "AES SubBytes S-Kutusu",
        signature: "aes_sbox(byte)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["cryptography"],
        description_en: "Exact FIPS-197 Rijndael GF(2^8) inverse + affine S-Box substitution.",
        description_tr: "Tam FIPS-197 Rijndael GF(2^8) tersi + afin S-Kutusu dönüşümü.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "aes_sbox(83)",
            expected_exact_contains: "237",
        }],
    },
    OpSpec {
        id: "aes_gf_mul",
        name_en: "AES GF(2^8) Multiplication",
        name_tr: "AES GF(2^8) Cisim Çarpması",
        signature: "aes_gf_mul(a, b)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["cryptography", "coding-theory"],
        description_en: "Exact polynomial multiplication in GF(2^8) modulo x^8 + x^4 + x^3 + x + 1 (0x11B).",
        description_tr: "x^8 + x^4 + x^3 + x + 1 (0x11B) modülünde tam GF(2^8) polinom çarpması.",
        properties: &["commutative", "associative"],
        golden_examples: &[GoldenExample {
            input: "aes_gf_mul(87, 131)",
            expected_exact_contains: "193",
        }],
    },
    OpSpec {
        id: "lfsr",
        name_en: "Linear Feedback Shift Register",
        name_tr: "Doğrusal Geri Beslemeli Kaydırma Yazmacı (LFSR)",
        signature: "lfsr(taps, seed, steps)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["cryptography"],
        description_en: "Generates deterministic Fibonacci LFSR keystream bits from 1-based tap positions.",
        description_tr: "1-tabanlı geri besleme uçlarından deterministik Fibonacci LFSR bit dizisi üretir.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "lfsr([4, 3], [1, 0, 0, 1], 5)",
            expected_exact_contains: "[1, 0, 0, 1, 1]",
        }],
    },
    OpSpec {
        id: "hamming_encode",
        name_en: "Hamming(7,4) Encoder",
        name_tr: "Hamming(7,4) Kodlayıcı",
        signature: "hamming_encode(bits)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["coding-theory"],
        description_en: "Encodes 4-bit blocks into single-error-correcting Hamming(7,4) codewords.",
        description_tr: "4-bit veri bloklarını tek-bit hata düzelten Hamming(7,4) kod sözcüklerine dönüştürür.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "hamming_encode([1, 0, 1, 1])",
            expected_exact_contains: "[0, 1, 1, 0, 0, 1, 1]",
        }],
    },
    OpSpec {
        id: "hamming_decode",
        name_en: "Hamming(7,4) Syndrome Decoder",
        name_tr: "Hamming(7,4) Sendrom Çözücü",
        signature: "hamming_decode(bits)",
        category: OpCategory::NumberTheory,
        status: OpStatus::Implemented,
        course_slugs: &["coding-theory"],
        description_en: "Computes 3-bit syndrome, repairs any single-bit flip, and returns decoded bits + error index.",
        description_tr: "3-bit sendromla tek-bit hatayı onarır, çözülen veriyi ve hata konumunu döndürür.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "hamming_decode([0, 1, 1, 0, 1, 1, 1])",
            expected_exact_contains: "list([1, 0, 1, 1], 5)",
        }],
    },
    OpSpec {
        id: "linear_code_weight",
        name_en: "Linear Code Minimum Distance",
        name_tr: "Doğrusal Kod Minimum Uzaklığı (d_min)",
        signature: "linear_code_weight(G)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["coding-theory"],
        description_en: "Computes exact minimum Hamming weight d_min across all nonzero codewords of binary generator matrix G.",
        description_tr: "İkili üreteç matrisi G'nin sıfır olmayan tüm kod sözcükleri üzerinden tam d_min ağırlığını bulur.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "linear_code_weight([[1,0,0,0,1,1,0],[0,1,0,0,1,0,1],[0,0,1,0,0,1,1],[0,0,0,1,1,1,1]])",
            expected_exact_contains: "3",
        }],
    },
    // --- v0.4 / v0.4.x / v0.5 / v0.6+ Structures, Proof, Statistics, PDE, Geometry & Lean 4 ---
    OpSpec {
        id: "lebesgue_measure",
        name_en: "1D Exact Lebesgue Measure",
        name_tr: "1B Tam Lebesgue Ölçüsü",
        signature: "lebesgue_measure(set)",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["real-analysis"],
        description_en: "Computes exact 1D Lebesgue measure m(A) including fat Cantor sets m(C_α) = 1 - α.",
        description_tr: "Kalın Cantor kümeleri m(C_α) = 1 - α dahil tam 1B Lebesgue ölçüsünü hesaplar.",
        properties: &[],
        golden_examples: &[
            GoldenExample {
                input: "lebesgue_measure(\"fat_cantor(1/3)\")",
                expected_exact_contains: "2/3",
            },
            GoldenExample {
                input: "lebesgue_measure(\"[0, 1] U [2, 5]\")",
                expected_exact_contains: "4",
            },
        ],
    },
    OpSpec {
        id: "set_classify",
        name_en: "1D RealSet Topological & Borel Classifier",
        name_tr: "1B Gerçel Küme Topolojik ve Borel Sınıflandırıcı",
        signature: "set_classify(set)",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["real-analysis", "topology"],
        description_en: "Classifies open/closed/compact/connected/dense/nowhere_dense/Borel/F_σ/G_δ properties with zero false positives.",
        description_tr: "Açık/kapalı/kompakt/bağlantılı/yoğun/Borel/F_σ/G_δ özelliklerini sıfır yanlış pozitif ile sınıflandırır.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "set_classify(\"harmonic\")",
            expected_exact_contains: "NOT closed",
        }],
    },
    OpSpec {
        id: "topology_check",
        name_en: "Finite Topology Axiom & Separation Checker",
        name_tr: "Sonlu Topoloji Aksiyom ve Ayırma Denetleyici",
        signature: "topology_check(n, opens)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["topology"],
        description_en: "Verifies finite topology axioms (with concrete counterexamples), connectedness, and T0–T4 axioms.",
        description_tr: "Sonlu topoloji aksiyomlarını (somut karşı-örnekli), bağlantılılığı ve T0–T4 aksiyomlarını doğrular.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "topology_check(2, \"[[], [1], [0, 1]]\")",
            expected_exact_contains: "T0=true, T1=false",
        }],
    },
    OpSpec {
        id: "sigma_algebra_generate",
        name_en: "Minimal-Atom σ-Algebra Generator",
        name_tr: "Minimal-Atom σ-Cebir Üretici",
        signature: "sigma_algebra_generate(n, generators)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["real-analysis", "probability-theory"],
        description_en: "Computes minimal-atom partition and exact |σ(G)| = 2^k without 2^n blowup up to |X| = 62.",
        description_tr: "|X| = 62'ye kadar 2^n patlaması olmadan minimal atomları ve tam |σ(G)| = 2^k boyutunu hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "sigma_algebra_generate(20, \"[[0,1,2,3], [2,3,4,5]]\")",
            expected_exact_contains: "list(4, 16",
        }],
    },
    OpSpec {
        id: "group_check",
        name_en: "Finite Group Cayley Table Verifier",
        name_tr: "Sonlu Grup Cayley Tablosu Doğrulayıcı",
        signature: "group_check(table)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["abstract-algebra-1"],
        description_en: "Checks group axioms, Abelianness, element orders, subgroups, and normal subgroups with (a,b,c) counterexamples.",
        description_tr: "Grup aksiyomlarını, değişmeliliği, mertebeleri, alt grupları ve normal alt grupları (a,b,c) karşı-örnekli doğrular.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "group_check([[0, 1, 2], [1, 2, 0], [2, 0, 1]])",
            expected_exact_contains: "valid group (order=3",
        }],
    },
    OpSpec {
        id: "ring_check",
        name_en: "Finite Ring & Field Cayley Verifier",
        name_tr: "Sonlu Halka ve Cisim Doğrulayıcı",
        signature: "ring_check(add_table, mul_table)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["abstract-algebra-2", "abstract-algebra-3"],
        description_en: "Checks ring/field axioms, distributivity counterexamples, units, zero divisors, and integral domain status.",
        description_tr: "Halka/cisim aksiyomlarını, dağılma karşı-örneklerini, birimleri ve sıfır bölenleri doğrular.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "ring_check([[0,1,2],[1,2,0],[2,0,1]], [[0,0,0],[0,1,2],[0,2,1]])",
            expected_exact_contains: "field=true",
        }],
    },
    OpSpec {
        id: "tautology",
        name_en: "Propositional Logic Tautology & SAT",
        name_tr: "Önermeler Mantığı Totoloji ve SAT",
        signature: "tautology(formula)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["foundations-logic"],
        description_en: "Exact truth-table tautology checker returning concrete falsifying assignments when invalid.",
        description_tr: "Kesin doğruluk tablosuyla totoloji kontrolü yapar; geçersizse somut yanlışlayıcı atama verir.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "tautology(\"(p -> q) <-> (!p | q)\")",
            expected_exact_contains: "true",
        }],
    },
    OpSpec {
        id: "decide",
        name_en: "Layer 1 Mathematical Decision Engine",
        name_tr: "Katman 1 Matematiksel Karar Motoru",
        signature: "decide(claim)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["foundations-logic", "real-analysis", "topology"],
        description_en: "Three-valued zero-false-positive decision engine (Proven | Refuted with counterexample | Unknown).",
        description_tr: "Sıfır yanlış pozitifli üç değerli karar motoru (Kanıtlı | Karşı-örnekle çürütülmüş | Bilinmiyor).",
        properties: &[],
        golden_examples: &[
            GoldenExample {
                input: "decide(\"x^2 - 2*x + 2 > 0\")",
                expected_exact_contains: "proven",
            },
            GoldenExample {
                input: "decide(\"x^3 >= 0\")",
                expected_exact_contains: "x = -1",
            },
        ],
    },
    OpSpec {
        id: "proof_check",
        name_en: "Layer 2 Interactive Proof Notebook Checker",
        name_tr: "Katman 2 Etkileşimli İspat Defteri Doğrulayıcı",
        signature: "proof_check(steps)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["foundations-logic", "analysis-1", "advanced-analysis"],
        description_en: "Verifies line-by-line equational/inequality chains, induction, and 1D ε-δ limit transitions.",
        description_tr: "Satır satır eşitlik/eşitsizlik zincirlerini, tümevarımı ve 1B ε-δ limit adımlarını doğrular.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "proof_check([\"x^2 - 2*x + 2\", \"(x - 1)^2 + 1\", \">= 1\"])",
            expected_exact_contains: "proven",
        }],
    },
    OpSpec {
        id: "linreg",
        name_en: "OLS Linear Regression & Descriptive Statistics",
        name_tr: "EKK Doğrusal Regresyon ve Betimsel İstatistik",
        signature: "linreg(xs, ys)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["mathematical-statistics"],
        description_en: "Computes OLS simple linear regression [slope, intercept, R²] along with mean/variance/t_test/chi2_test.",
        description_tr: "EKK doğrusal regresyon [eğim, kesişim, R²] ile ortalama/varyans/t-testi/ki-kare testlerini hesaplar.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "linreg([1, 2, 3, 4], [3, 5, 7, 9])",
            expected_exact_contains: "[2, 1, 1]",
        }],
    },
    OpSpec {
        id: "markov_stationary",
        name_en: "Exact Rational Markov Stationary Distribution",
        name_tr: "Tam Rasyonel Markov Durağan Dağılımı",
        signature: "markov_stationary(P)",
        category: OpCategory::LinearAlgebra,
        status: OpStatus::Implemented,
        course_slugs: &["stochastic-processes"],
        description_en: "Solves πP = π, ∑π = 1 in exact rational arithmetic Q (plus absorbing chains N, B and M/M/1, M/M/c queues).",
        description_tr: "πP = π, ∑π = 1 sistemini tam rasyonel Q aritmetiğinde çözer (soğuran zincirler ve M/M/1-c kuyruklarıyla).",
        properties: &[],
        golden_examples: &[
            GoldenExample {
                input: "markov_stationary([[1/2, 1/2], [1/4, 3/4]])",
                expected_exact_contains: "[1/3, 2/3]",
            },
            GoldenExample {
                input: "queue_mm1(3, 5)",
                expected_exact_contains: "[3/5, 3/2, 9/10, 1/2, 3/10]",
            },
        ],
    },
    OpSpec {
        id: "is_convex",
        name_en: "Symbolic & Hessian PSD Convexity Checker",
        name_tr: "Sembolik ve Hessian PSD Konvekslik Denetleyici",
        signature: "is_convex(expr, var_or_vars)",
        category: OpCategory::Calculus,
        status: OpStatus::Implemented,
        course_slugs: &["convex-analysis", "analysis-4"],
        description_en: "Checks 1D f''(x) >= 0 and N-D Hessian PSD with concrete counterexamples when non-convex.",
        description_tr: "1B f''(x) >= 0 ve NB Hessian PSD konvekslik kontrolü yapar; değilse somut karşı-örnek verir.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "is_convex(x^4 + x^2 + 1, x)",
            expected_exact_contains: "convex",
        }],
    },
    OpSpec {
        id: "pde_laplace_2d",
        name_en: "1D Heat/Wave & 2D Laplace PDE Grid Solvers",
        name_tr: "1B Isı/Dalga ve 2B Laplace PDE Izgara Çözücüleri",
        signature: "pde_laplace_2d(nx, ny, top, bottom, left, right)",
        category: OpCategory::DifferentialEquations,
        status: OpStatus::Implemented,
        course_slugs: &["pde"],
        description_en: "CFL-checked explicit 1D heat/wave PDE solvers and 2D Laplace Gauss–Seidel relaxation solver.",
        description_tr: "CFL denetimli 1B ısı/dalga PDE çözücüleri ve 2B Laplace Gauss–Seidel gevşetme çözücüsü.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "pde_laplace_2d(10, 10, 100, 0, 0, 0)",
            expected_exact_contains: "25",
        }],
    },
    OpSpec {
        id: "triangle_solve",
        name_en: "Exact Multi-Solution Triangle Solver",
        name_tr: "Tam Çok-Çözümlü Üçgen Çözücü",
        signature: "triangle_solve(kind, p1, p2, p3)",
        category: OpCategory::Algebra,
        status: OpStatus::Implemented,
        course_slugs: &["analytic-geometry"],
        description_en: "Solves SSS, SAS, ASA, AAS, and ambiguous two-solution SSA triangles with area, perimeter, inradius, and circumradius.",
        description_tr: "SSS, SAS, ASA, AAS ve iki çözümlü SSA üçgenlerini alan, çevre ve iç/dış teğet yarıçaplarla çözer.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "triangle_solve(\"SSS\", 3, 4, 5)",
            expected_exact_contains: "[3, 4, 5]",
        }],
    },
    OpSpec {
        id: "geom_solve",
        name_en: "Numeric Geometry Constraint Solver",
        name_tr: "Sayısal Geometri Kısıt Çözücü",
        signature: "geom_solve(points, constraints)",
        category: OpCategory::FutureExtensions,
        status: OpStatus::Implemented,
        course_slugs: &["analytic-geometry", "differential-geometry"],
        description_en: "2D/3D analytic-Jacobian Levenberg–Marquardt geometric constraint solver (residual < 1e-10).",
        description_tr: "Analitik Jacobianlı Levenberg–Marquardt 2B/3B geometrik kısıt çözücü (kalıntı < 1e-10).",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "geom_solve([[0,0],[3,0],[0.5,3.2]], [[\"fixed\",0,0,0],[\"fixed\",1,3,0],[\"dist\",0,2,4],[\"dist\",1,2,5]])",
            expected_exact_contains: "[0, 4]",
        }],
    },
    OpSpec {
        id: "lean_verify",
        name_en: "Lean 4 Theorem Emitter & External LSP Bridge",
        name_tr: "Lean 4 Teorem Üretici ve Harici LSP Köprüsü",
        signature: "lean_emit(claim) / lean_verify(claim)",
        category: OpCategory::FutureExtensions,
        status: OpStatus::Implemented,
        course_slugs: &["foundations-logic", "functional-analysis", "topology"],
        description_en: "Emits valid Lean 4 theorem source and verifies via external local `lean --server` LSP JSON-RPC.",
        description_tr: "Geçerli Lean 4 teorem kaynağı üretir ve harici yerel `lean --server` LSP üzerinden doğrular.",
        properties: &[],
        golden_examples: &[GoldenExample {
            input: "lean_emit(\"2 + 2 = 4\")",
            expected_exact_contains: "theorem mathrix_claim",
        }],
    },
];

/// Looks up an [`OpSpec`] by canonical lowercase `id`.
pub fn lookup_op(id: &str) -> Option<&'static OpSpec> {
    OP_SPECS
        .iter()
        .find(|spec| spec.id.eq_ignore_ascii_case(id))
}

/// Looks up a [`PropSpec`] by canonical lowercase `id`.
pub fn lookup_prop(id: &str) -> Option<&'static PropSpec> {
    PROP_SPECS
        .iter()
        .find(|spec| spec.id.eq_ignore_ascii_case(id))
}

/// Returns all operations belonging to `category`.
pub fn ops_by_category(category: OpCategory) -> Vec<&'static OpSpec> {
    OP_SPECS
        .iter()
        .filter(|spec| spec.category == category)
        .collect()
}

/// Returns all operations mapped to a curriculum `course_slug`.
pub fn ops_for_course(course_slug: &str) -> Vec<&'static OpSpec> {
    OP_SPECS
        .iter()
        .filter(|spec| spec.course_slugs.contains(&course_slug))
        .collect()
}

/// Turkish- and Unicode-aware case folding for bilingual EN/TR operation search.
///
/// Handles dotted/dotless `İ`/`I`/`ı`/`i`, combining dot `U+0307`, and Turkish letters
/// `Ç`/`ç`, `Ğ`/`ğ`, `Ö`/`ö`, `Ş`/`ş`, `Ü`/`ü` cleanly so queries like `"İNT"`, `"TÜREV"`,
/// `"ÜÇGEN"`, and `"ÇARPAN"` always match their Turkish operation titles and descriptions.
fn fold_tr_lower(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'İ' | 'I' | 'ı' | 'i' => out.push('i'),
            '\u{0307}' => {}
            _ => {
                for lc in ch.to_lowercase() {
                    if lc != '\u{0307}' {
                        out.push(lc);
                    }
                }
            }
        }
    }
    out
}

/// Case-insensitive (Unicode + Turkish-aware) substring search across operation IDs, EN/TR names,
/// and descriptions.
pub fn search_ops(query: &str) -> Vec<&'static OpSpec> {
    let q = fold_tr_lower(query.trim());
    if q.is_empty() {
        return OP_SPECS.iter().collect();
    }
    OP_SPECS
        .iter()
        .filter(|spec| {
            fold_tr_lower(spec.id).contains(&q)
                || fold_tr_lower(spec.name_en).contains(&q)
                || fold_tr_lower(spec.name_tr).contains(&q)
                || fold_tr_lower(spec.description_en).contains(&q)
                || fold_tr_lower(spec.description_tr).contains(&q)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn registry_ids_are_unique_and_property_references_are_valid() {
        let mut op_ids = HashSet::new();
        for op in OP_SPECS {
            assert!(op_ids.insert(op.id), "duplicate OpSpec id `{}`", op.id);
            assert!(!op.name_en.is_empty() && !op.name_tr.is_empty());
            assert!(!op.signature.is_empty());
            for &prop in op.properties {
                assert!(
                    lookup_prop(prop).is_some(),
                    "OpSpec `{}` references unknown PropSpec `{prop}`",
                    op.id
                );
            }
            if op.status == OpStatus::Implemented {
                assert!(
                    !op.golden_examples.is_empty(),
                    "Implemented OpSpec `{}` must provide at least one golden example",
                    op.id
                );
            }
        }
        assert!(OP_SPECS.len() >= 25);
        assert!(PROP_SPECS.len() >= 8);
    }

    #[test]
    fn lookup_search_and_course_filters_work() {
        assert_eq!(
            lookup_op("dsolve").unwrap().category,
            OpCategory::DifferentialEquations
        );
        assert!(lookup_prop("linear").is_some());
        assert!(!ops_by_category(OpCategory::LinearAlgebra).is_empty());
        assert!(ops_for_course("ode").iter().any(|op| op.id == "dsolve"));
        assert!(search_ops("determinant").iter().any(|op| op.id == "det"));
    }

    #[test]
    fn audit_course_slugs_canonical_and_turkish_unicode_search() {
        // Canonical course slugs match curriculum map (zero stale `financial-math` / `convex-optimization`).
        assert!(
            ops_for_course("financial-mathematics").len() >= 4,
            "expected >= 4 financial-mathematics ops"
        );
        assert!(
            ops_for_course("convex-analysis").len() >= 2,
            "expected convex-analysis to cover both is_convex and lp_solve"
        );
        assert!(ops_for_course("financial-math").is_empty());
        assert!(ops_for_course("convex-optimization").is_empty());

        // Turkish Unicode case-insensitive search (İ/I/ı/i, Ü/ü, Ç/ç, Ö/ö, Ş/ş, Ğ/ğ).
        assert!(
            search_ops("İNT").iter().any(|op| op.id == "integrate"),
            "query `İNT` must match Turkish integral ops"
        );
        assert!(
            search_ops("TÜREV").iter().any(|op| op.id == "diff"),
            "query `TÜREV` must match Turkish derivative ops"
        );
        assert!(
            search_ops("üçgen")
                .iter()
                .any(|op| op.id == "triangle_solve"),
            "query `üçgen` must match triangle_solve"
        );
        assert!(
            search_ops("ÜÇGEN")
                .iter()
                .any(|op| op.id == "triangle_solve"),
            "uppercase `ÜÇGEN` must match triangle_solve"
        );
        assert!(
            search_ops("ÇARPAN").iter().any(|op| op.id == "factor"),
            "uppercase `ÇARPAN` must match factor"
        );
    }
}
