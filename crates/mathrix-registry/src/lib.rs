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
    // --- Planned Roadmap Extensions (v0.2–v0.6+) ---
    OpSpec {
        id: "qqbar",
        name_en: "Exact Algebraic Numbers (FLINT)",
        name_tr: "Tam Cebirsel Sayılar (FLINT)",
        signature: "qqbar(poly)",
        category: OpCategory::FutureExtensions,
        status: OpStatus::Planned,
        course_slugs: &["abstract-algebra-3", "number-theory"],
        description_en: "Exact algebraic number field arithmetic via optional FLINT dynamic bridge (v0.2).",
        description_tr: "İsteğe bağlı FLINT dinamik köprüsüyle tam cebirsel sayı cismi aritmetiği (v0.2).",
        properties: &[],
        golden_examples: &[],
    },
    OpSpec {
        id: "geom_solve",
        name_en: "Numeric Geometry Constraint Solver",
        name_tr: "Sayısal Geometri Kısıt Çözücü",
        signature: "geom_solve(constraints)",
        category: OpCategory::FutureExtensions,
        status: OpStatus::Planned,
        course_slugs: &["analytic-geometry", "differential-geometry"],
        description_en: "2D/3D geometric constraint satisfaction via Levenberg–Marquardt / DogLeg (v0.6+).",
        description_tr: "Levenberg–Marquardt / DogLeg ile 2D/3D geometrik kısıt çözücü (v0.6+).",
        properties: &[],
        golden_examples: &[],
    },
    OpSpec {
        id: "lean_verify",
        name_en: "Lean 4 External Proof Verification",
        name_tr: "Lean 4 Harici İspat Doğrulama",
        signature: "lean_verify(theorem)",
        category: OpCategory::FutureExtensions,
        status: OpStatus::Planned,
        course_slugs: &["foundations-logic", "functional-analysis", "topology"],
        description_en: "Delegates abstract theorem verification to an external local Lean 4 LSP server (v0.6+).",
        description_tr: "Soyut teorem doğrulamasını harici yerel Lean 4 LSP sunucusuna devreder (v0.6+).",
        properties: &[],
        golden_examples: &[],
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

/// Case-insensitive substring search across operation IDs, EN/TR names, and descriptions.
pub fn search_ops(query: &str) -> Vec<&'static OpSpec> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return OP_SPECS.iter().collect();
    }
    OP_SPECS
        .iter()
        .filter(|spec| {
            spec.id.to_ascii_lowercase().contains(&q)
                || spec.name_en.to_ascii_lowercase().contains(&q)
                || spec.name_tr.to_ascii_lowercase().contains(&q)
                || spec.description_en.to_ascii_lowercase().contains(&q)
                || spec.description_tr.to_ascii_lowercase().contains(&q)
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
}
