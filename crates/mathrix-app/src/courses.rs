//! Structured Undergraduate Mathematics Curriculum Catalog (`5 departments, 34 courses`)
//! synchronized with `docs/architecture/05-curriculum-map.md`, surfaced via the on-demand
//! `Courses / Dersler` drawer modal (`Ctrl+D` or `Ctrl+K → Courses`).

use mathrix_proto::LangDto;

use crate::i18n::fold_turkish_search;

/// Top-level academic department grouping the 34 curriculum courses.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Department {
    FoundationsAlgebra,
    Analysis,
    GeometryDe,
    ProbStats,
    AppliedMath,
}

impl Department {
    pub(crate) const ALL: [Self; 5] = [
        Self::FoundationsAlgebra,
        Self::Analysis,
        Self::GeometryDe,
        Self::ProbStats,
        Self::AppliedMath,
    ];

    pub(crate) const fn label(self, lang: LangDto) -> &'static str {
        match (self, lang) {
            (Self::FoundationsAlgebra, LangDto::En) => "Foundations & Algebra",
            (Self::FoundationsAlgebra, LangDto::Tr) => "Temeller & Cebir",
            (Self::Analysis, LangDto::En) => "Analysis",
            (Self::Analysis, LangDto::Tr) => "Analiz",
            (Self::GeometryDe, LangDto::En) => "Geometry & DE",
            (Self::GeometryDe, LangDto::Tr) => "Geometri & Dif. Denk.",
            (Self::ProbStats, LangDto::En) => "Prob. & Statistics",
            (Self::ProbStats, LangDto::Tr) => "Olasılık & İstatistik",
            (Self::AppliedMath, LangDto::En) => "Applied Math",
            (Self::AppliedMath, LangDto::Tr) => "Uygulamalı Mat.",
        }
    }
}

/// Implementation readiness status for each course.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CourseStatus {
    /// Core interactive solvers/visualizers are live in this build.
    Active,
    /// Retained for future elective expansions (all 34/34 core courses are now [`Self::Active`]).
    #[allow(dead_code)]
    Planned,
}

impl CourseStatus {
    pub(crate) const fn badge(self, lang: LangDto) -> &'static str {
        match (self, lang) {
            (Self::Active, LangDto::En) => "Active",
            (Self::Active, LangDto::Tr) => "Aktif",
            (Self::Planned, LangDto::En) => "Planned",
            (Self::Planned, LangDto::Tr) => "Planlı",
        }
    }
}

/// Action triggered when clicking an example inside a course card.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CourseExampleAction {
    /// Evaluates or solves the expression directly inside the Worksheet stream.
    Worksheet,
    /// Opens the curve directly inside the GeoGebra-style `Graphing` studio.
    Graph2D,
    /// Opens the polar curve `r = f(theta)` directly inside `Graphing`.
    GraphPolar,
}

/// One live clickable example attached to a curriculum course.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct CourseExample {
    pub(crate) label_en: &'static str,
    pub(crate) label_tr: &'static str,
    pub(crate) code: &'static str,
    pub(crate) action: CourseExampleAction,
}

impl CourseExample {
    pub(crate) const fn label(&self, lang: LangDto) -> &'static str {
        match lang {
            LangDto::En => self.label_en,
            LangDto::Tr => self.label_tr,
        }
    }
}

/// Single structured undergraduate mathematics course card.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct CourseEntry {
    pub(crate) number: u8,
    pub(crate) slug: &'static str,
    pub(crate) dept: Department,
    pub(crate) title_en: &'static str,
    pub(crate) title_tr: &'static str,
    pub(crate) topics_en: &'static str,
    pub(crate) topics_tr: &'static str,
    pub(crate) status: CourseStatus,
    pub(crate) examples: &'static [CourseExample],
}

impl CourseEntry {
    pub(crate) const fn title(&self, lang: LangDto) -> &'static str {
        match lang {
            LangDto::En => self.title_en,
            LangDto::Tr => self.title_tr,
        }
    }

    pub(crate) const fn topics(&self, lang: LangDto) -> &'static str {
        match lang {
            LangDto::En => self.topics_en,
            LangDto::Tr => self.topics_tr,
        }
    }

    pub(crate) fn matches_query(&self, folded_query: &str) -> bool {
        if folded_query.is_empty() {
            return true;
        }
        fold_turkish_search(self.title_en).contains(folded_query)
            || fold_turkish_search(self.title_tr).contains(folded_query)
            || fold_turkish_search(self.topics_en).contains(folded_query)
            || fold_turkish_search(self.topics_tr).contains(folded_query)
            || fold_turkish_search(self.slug).contains(folded_query)
    }
}

/// Complete 5-department, 34-course undergraduate curriculum catalog (`05-curriculum-map.md`).
pub(crate) const COURSES: &[CourseEntry] = &[
    // --- Department 1: Foundations & Algebra (8 courses) ---
    CourseEntry {
        number: 1,
        slug: "foundations-logic",
        dept: Department::FoundationsAlgebra,
        title_en: "Foundations of Mathematics & Logic",
        title_tr: "Matematiğin Temelleri ve Mantık",
        topics_en: "Propositional logic (tautology/SAT), Layer 1–2 proofs, binomial counting, identities",
        topics_tr: "Önermeler mantığı (totoloji/SAT), Katman 1–2 ispatlar, binom sayma, özdeşlikler",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Tautology (p -> q) <-> (!p | q)",
                label_tr: "Totoloji (p -> q) <-> (!p | q)",
                code: "tautology(\"(p -> q) <-> (!p | q)\")",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Proof notebook check (x+1)^2",
                label_tr: "İspat defteri kontrolü",
                code: "proof_check([\"x^2 - 2*x + 2\", \"(x - 1)^2 + 1\", \">= 1\"])",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 2,
        slug: "number-theory",
        dept: Department::FoundationsAlgebra,
        title_en: "Number Theory 1 & 2",
        title_tr: "Sayılar Teorisi 1 & 2",
        topics_en: "Primes, Brent–Pollard Rho factoring, GCD/Bézout, CRT, Euler φ, Jacobi",
        topics_tr: "Asallar, çarpanlara ayırma, EBOB/Bézout, Çin Kalan, Euler φ, Jacobi",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Factor Hardy–Ramanujan 1729",
                label_tr: "1729 asal çarpanları",
                code: "factor(1729)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "CRT x ≡ 2 (3), x ≡ 3 (5)",
                label_tr: "Çin Kalan: crt(2, 3, 3, 5)",
                code: "crt(2, 3, 3, 5)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 3,
        slug: "linear-algebra",
        dept: Department::FoundationsAlgebra,
        title_en: "Linear Algebra",
        title_tr: "Lineer Cebir",
        topics_en: "Exact rational matrices, det, inv, RREF, rank, nullspace, LU/QR/SVD, eigenvalues",
        topics_tr: "Tam rasyonel matrisler, det, ters, RREF, rank, çekirdek, LU/QR/SVD, özdeğerler",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Exact determinant det([[1,2],[3,4]])",
                label_tr: "Tam determinant det([[1,2],[3,4]])",
                code: "det([[1, 2], [3, 4]])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Eigenvalues eig([[2,1],[1,2]])",
                label_tr: "Özdeğerler eig([[2,1],[1,2]])",
                code: "eig([[2, 1], [1, 2]])",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 4,
        slug: "abstract-algebra-1",
        dept: Department::FoundationsAlgebra,
        title_en: "Abstract Algebra 1: Groups",
        title_tr: "Soyut Cebir 1: Gruplar",
        topics_en: "Cayley table verification, associativity counterexamples, orders, subgroups & normal subgroups",
        topics_tr: "Cayley tablosu doğrulama, birleşmelilik karşı-örneği, mertebeler, alt ve normal alt gruplar",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Verify Z/3Z group & subgroups",
                label_tr: "Z/3Z grubu ve alt gruplarını doğrula",
                code: "group_check([[0, 1, 2], [1, 2, 0], [2, 0, 1]])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Order of (Z/36Z)* via φ(36)",
                label_tr: "(Z/36Z)* mertebesi φ(36)",
                code: "totient(36)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 5,
        slug: "abstract-algebra-2",
        dept: Department::FoundationsAlgebra,
        title_en: "Abstract Algebra 2: Rings & Ideals",
        title_tr: "Soyut Cebir 2: Halkalar ve İdealler",
        topics_en: "Ring/ideal axioms, zero divisors, units, Bézout identity, integral domains",
        topics_tr: "Halka/ideal aksiyomları, sıfır bölenler, birimler, Bézout özdeşliği, tamlık bölgeleri",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Check Z/4Z ring & zero divisors",
                label_tr: "Z/4Z halkası ve sıfır bölenler",
                code: "ring_check([[0,1,2,3],[1,2,3,0],[2,3,0,1],[3,0,1,2]], [[0,0,0,0],[0,1,2,3],[0,2,0,2],[0,3,2,1]])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Extended Euclid egcd(240, 46)",
                label_tr: "Genişletilmiş Öklid egcd(240, 46)",
                code: "egcd(240, 46)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 6,
        slug: "abstract-algebra-3",
        dept: Department::FoundationsAlgebra,
        title_en: "Abstract Algebra 3: Field Extensions",
        title_tr: "Soyut Cebir 3: Cisim Genişlemeleri",
        topics_en: "Finite fields F_p & GF(2^8), radical extensions, algebraic roots, splitting fields",
        topics_tr: "Sonlu cisimler F_p & GF(2^8), köklü genişlemeler, cebirsel kökler, ayrılış cisimleri",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Verify finite field F_3",
                label_tr: "Sonlu cisim F_3 doğrulaması",
                code: "ring_check([[0,1,2],[1,2,0],[2,0,1]], [[0,0,0],[0,1,2],[0,2,1]])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Quadratic extension x^2 - 4x + 2 = 0",
                label_tr: "İkinci derece kökler x^2 - 4x + 2 = 0",
                code: "x^2 - 4*x + 2 = 0",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 7,
        slug: "abstract-algebra-4",
        dept: Department::FoundationsAlgebra,
        title_en: "Abstract Algebra 4: Modules",
        title_tr: "Soyut Cebir 4: Modüller",
        topics_en: "Finitely generated Z-modules, exact rational RREF/nullspace, invariant factor decomposition",
        topics_tr: "Sonlu üretilmiş Z-modüller, tam rasyonel RREF/çekirdek, değişmez çarpan ayrışımı",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Exact RREF of Z-module relations",
                label_tr: "Z-modül bağıntılarının tam RREF biçimi",
                code: "rref([[2, 4, 6], [1, 3, 5]])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Abelian group invariants factor(72)",
                label_tr: "Abelyen grup çarpanları factor(72)",
                code: "factor(72)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 8,
        slug: "elliptic-curves",
        dept: Department::FoundationsAlgebra,
        title_en: "Elliptic Curves",
        title_tr: "Eliptik Eğriler",
        topics_en: "Weierstrass curves over F_p, point addition/doubling, scalar mul, group order",
        topics_tr: "F_p üzerinde Weierstrass eğrileri, nokta toplama, skaler çarpma, grup mertebesi",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "EC scalar mul [2](5,1) on E(F_17)",
                label_tr: "E(F_17) skaler çarpma [2](5,1)",
                code: "ec_mul(17, 2, 2, 2, 5, 1)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Enumerate E(F_17) order & lattice",
                label_tr: "E(F_17) noktaları ve mertebesi",
                code: "ec_points(17, 2, 2)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    // --- Department 2: Analysis (10 courses) ---
    CourseEntry {
        number: 9,
        slug: "analysis-1",
        dept: Department::Analysis,
        title_en: "Analysis 1: Foundations",
        title_tr: "Analiz 1: Temeller",
        topics_en: "Real limits, one-sided limits, continuity, indeterminate forms",
        topics_tr: "Gerçel limitler, tek taraflı limitler, süreklilik, belirsizlikler",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Euler limit (1 + 1/x)^x → e",
                label_tr: "Euler limiti (1 + 1/x)^x → e",
                code: "limit((1 + 1/x)^x, x, inf)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Sinc limit sin(x)/x → 1",
                label_tr: "Sinc limiti sin(x)/x → 1",
                code: "limit(sin(x)/x, x, 0)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 10,
        slug: "analysis-2",
        dept: Department::Analysis,
        title_en: "Analysis 2: Differentiation & Integration",
        title_tr: "Analiz 2: Türev ve İntegral",
        topics_en: "Symbolic diff, L'Hôpital, Rubi Ph1 antiderivatives, definite & improper integrals",
        topics_tr: "Sembolik türev, L'Hôpital, belirsiz/belirli ve genelleştirilmiş integraller",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Indefinite ∫ x·exp(x^2) dx",
                label_tr: "Belirsiz ∫ x·exp(x^2) dx",
                code: "integrate(x * exp(x^2), x)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Improper ∫_0^∞ 1/(1+x^2) dx = π/2",
                label_tr: "Genelleştirilmiş ∫_0^∞ 1/(1+x^2) dx",
                code: "integrate(1/(1 + x^2), x, 0, inf)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 11,
        slug: "analysis-3",
        dept: Department::Analysis,
        title_en: "Analysis 3: Function Sequences & Series",
        title_tr: "Analiz 3: Fonksiyon Dizileri ve Seriler",
        topics_en: "Improper integrals, uniform convergence, Fourier coefficients",
        topics_tr: "Genelleştirilmiş integraller, düzgün yakınsaklık, Fourier katsayıları",
        status: CourseStatus::Active,
        examples: &[CourseExample {
            label_en: "Improper ∫_0^∞ exp(-x) dx = 1",
            label_tr: "Genelleştirilmiş ∫_0^∞ exp(-x) dx = 1",
            code: "integrate(exp(-x), x, 0, inf)",
            action: CourseExampleAction::Worksheet,
        }],
    },
    CourseEntry {
        number: 12,
        slug: "analysis-4",
        dept: Department::Analysis,
        title_en: "Analysis 4: Multivariable Functions",
        title_tr: "Analiz 4: Çok Değişkenli Fonksiyonlar",
        topics_en: "Partial derivatives, gradients, Hessian PSD curvature, multivariable surfaces",
        topics_tr: "Kısmi türevler, gradyan, Hessian PSD eğriliği, çok değişkenli yüzeyler",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Partial d/dx (x^3*y + sin(x*y))",
                label_tr: "Kısmi türev d/dx (x^3*y + sin(x*y))",
                code: "diff(x^3*y + sin(x*y), x)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "2D Hessian convexity x^2 + y^2",
                label_tr: "2B Hessian konveksliği x^2 + y^2",
                code: "is_convex(x^2 + y^2, [x, y])",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 13,
        slug: "integral-calculus",
        dept: Department::Analysis,
        title_en: "Integral Calculus",
        title_tr: "İntegral Calculus",
        topics_en: "Integration by parts, partial fractions, multiple & line integrals",
        topics_tr: "Kısmi integrasyon, basit kesirler, çok katlı ve çizgi integralleri",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Partial fractions ∫ (2x+3)/(x^2+3x+2) dx",
                label_tr: "Basit kesirler ∫ (2x+3)/(x^2+3x+2) dx",
                code: "integrate((2*x + 3)/(x^2 + 3*x + 2), x)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Cyclic IBP ∫ exp(x)*sin(x) dx",
                label_tr: "Döngüsel kısmi ∫ exp(x)*sin(x) dx",
                code: "integrate(exp(x)*sin(x), x)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 14,
        slug: "real-analysis",
        dept: Department::Analysis,
        title_en: "Real Analysis",
        title_tr: "Reel Analiz",
        topics_en: "Exact Lebesgue measure m(C_α) = 1 - α, σ-algebras, Cantor/harmonic/Q/R\\Q Borel & Baire sets",
        topics_tr: "Tam Lebesgue ölçüsü m(C_α) = 1 - α, σ-cebirler, Cantor/{1/n}/Q/R\\Q Borel & Baire kümeleri",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Fat Cantor measure m(C_(1/3)) = 2/3",
                label_tr: "Kalın Cantor ölçüsü m(C_(1/3)) = 2/3",
                code: "lebesgue_measure(\"fat_cantor(1/3)\")",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Classify {1/n} (not closed!)",
                label_tr: "{1/n} sınıflandırması (kapalı değil!)",
                code: "set_classify(\"harmonic\")",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 15,
        slug: "complex-analysis",
        dept: Department::Analysis,
        title_en: "Complex Analysis",
        title_tr: "Kompleks Analiz",
        topics_en: "Complex roots, isolated pole residues, HSV Domain Coloring",
        topics_tr: "Karmaşık kökler, izole kutup kalıntıları (residue), HSV Domain Coloring",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Residue of sin(z)/z^4 at 0",
                label_tr: "sin(z)/z^4 kalıntısı (z=0)",
                code: "residue(sin(z)/z^4, z, 0)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Residue of 1/(z^2+1) at i",
                label_tr: "1/(z^2+1) kalıntısı (z=i)",
                code: "residue(1/(z^2 + 1), z, i)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 16,
        slug: "functional-analysis",
        dept: Department::Analysis,
        title_en: "Functional Analysis",
        title_tr: "Fonksiyonel Analiz",
        topics_en: "L^2 inner products, Euclidean norms, minimal-atom σ-algebras, Lean 4 theorem export",
        topics_tr: "L^2 iç çarpımları, Öklid normları, minimal-atom σ-cebirleri, Lean 4 teorem aktarımı",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "L^2 norm squared ∫_0^pi sin(x)^2 dx",
                label_tr: "L^2 norm karesi ∫_0^pi sin(x)^2 dx",
                code: "integrate(sin(x)^2, x, 0, pi)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Emit Lean 4 theorem source",
                label_tr: "Lean 4 teorem kaynağı üret",
                code: "lean_emit(\"x^2 - 1 = (x - 1)*(x + 1)\")",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 17,
        slug: "convex-analysis",
        dept: Department::Analysis,
        title_en: "Convex Analysis",
        title_tr: "Konveks Analiz",
        topics_en: "1D f''(x) >= 0 and N-D Hessian PSD convexity tests with concrete counterexamples",
        topics_tr: "1B f''(x) >= 0 ve NB Hessian PSD konvekslik testleri (somut karşı-örnekli)",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Prove convexity of x^4 + x^2 + 1",
                label_tr: "x^4 + x^2 + 1 konveksliğini kanıtla",
                code: "is_convex(x^4 + x^2 + 1, x)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Counterexample for non-convex x^3 - 3*x",
                label_tr: "Konveks olmayan x^3 - 3*x karşı-örneği",
                code: "is_convex(x^3 - 3*x, x)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 18,
        slug: "advanced-analysis",
        dept: Department::Analysis,
        title_en: "Advanced Analysis",
        title_tr: "İleri Analiz",
        topics_en: "High-order Taylor cancellations, Rubi Phase 2 radical/trig integrals, ε-δ proofs",
        topics_tr: "Yüksek mertebe Taylor açılımları, Rubi Faz 2 köklü/trig integraller, ε-δ ispatları",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Order-3 limit (tan(x)-sin(x))/x^3",
                label_tr: "3. mertebe limit (tan(x)-sin(x))/x^3",
                code: "limit((tan(x) - sin(x))/x^3, x, 0)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Rubi Ph2 ∫ sqrt(9 - x^2) dx",
                label_tr: "Rubi Faz 2 ∫ sqrt(9 - x^2) dx",
                code: "integrate(sqrt(9 - x^2), x)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    // --- Department 3: Geometry & Differential Equations (5 courses) ---
    CourseEntry {
        number: 19,
        slug: "analytic-geometry",
        dept: Department::GeometryDe,
        title_en: "Analytic Geometry",
        title_tr: "Analitik Geometri",
        topics_en: "2D Cartesian & Polar curves, tangent slopes, conics",
        topics_tr: "2D Kartezyen & Kutupsal eğriler, teğet eğimleri, konikler",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Plot Cardioid r = 1 + cos(theta)",
                label_tr: "Kardioid çiz r = 1 + cos(theta)",
                code: "r = 1 + cos(theta)",
                action: CourseExampleAction::GraphPolar,
            },
            CourseExample {
                label_en: "Plot Asymptote 1/(x - 1)",
                label_tr: "Asimptot çiz 1/(x - 1)",
                code: "1/(x - 1)",
                action: CourseExampleAction::Graph2D,
            },
        ],
    },
    CourseEntry {
        number: 20,
        slug: "ode",
        dept: Department::GeometryDe,
        title_en: "Ordinary Differential Equations",
        title_tr: "Diferansiyel Denklemler",
        topics_en: "Separable, logistic & linear ODEs, characteristic roots, IVPs, Dormand–Prince RK45",
        topics_tr: "Ayrılabilir, lojistik ve doğrusal ODE'ler, karakteristik kökler, IVP, Dormand–Prince RK45",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Damped oscillator y'' + 2y' + 5y = 0",
                label_tr: "Sönümlü salınıcı y'' + 2y' + 5y = 0",
                code: "dsolve(y'' + 2*y' + 5*y = 0, y, x, y(0) = 1, y'(0) = 1)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Logistic RK45 dy/dx = y(1-y)",
                label_tr: "Lojistik RK45 dy/dx = y(1-y)",
                code: "rk45(y*(1 - y), x, y, 0, 1/3, 2)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 21,
        slug: "pde",
        dept: Department::GeometryDe,
        title_en: "Partial Differential Equations",
        title_tr: "Kısmi Diferansiyel Denklemler",
        topics_en: "CFL-checked 1D heat & wave PDE grids, 2D Laplace relaxation, Fourier modes",
        topics_tr: "CFL denetimli 1B ısı & dalga PDE ızgaraları, 2B Laplace çözümü, Fourier modları",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "1D Heat PDE (CFL-checked FTCS)",
                label_tr: "1B Isı PDE (CFL denetimli)",
                code: "pde_heat_1d(0.1, 1, 20, 0.005, 20, sin(pi*x), x)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "2D Laplace PDE (top=100, sides=0)",
                label_tr: "2B Laplace PDE (üst=100, yanlar=0)",
                code: "pde_laplace_2d(10, 10, 100, 0, 0, 0)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 22,
        slug: "differential-geometry",
        dept: Department::GeometryDe,
        title_en: "Differential Geometry 1 & 2",
        title_tr: "Diferansiyel Geometri 1 & 2",
        topics_en: "Frenet frame (T,N,B), curvature κ & τ, surface I/II forms, Gauss K & Mean H",
        topics_tr: "Frenet çatısı (T,N,B), eğrilik κ & τ, yüzey I/II formları, Gauss K ve Ortalama H",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Helix Frenet frame & κ=τ=1/2",
                label_tr: "Helis Frenet çatısı & κ=τ=1/2",
                code: "frenet([cos(t), sin(t), t], t)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Saddle surface Gauss curvature K",
                label_tr: "Eyer yüzeyi Gauss eğriliği K",
                code: "surface_curvature([u, v, u*v], u, v)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 23,
        slug: "topology",
        dept: Department::GeometryDe,
        title_en: "Topology",
        title_tr: "Topoloji",
        topics_en: "Finite topology axioms (T0..T4), interior/closure/boundary, connectedness, compactness",
        topics_tr: "Sonlu topoloji aksiyomları (T0..T4), iç/kapanış/sınır, bağlantılılık, kompaktlık",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Check Sierpiński topology (T0, connected)",
                label_tr: "Sierpiński topolojisi (T0, bağlantılı)",
                code: "topology_check(2, \"[[], [1], [0, 1]]\")",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Closure of {1} in Sierpiński space",
                label_tr: "Sierpiński uzayında {1} kapanışı",
                code: "topology_closure(2, \"[[], [1], [0, 1]]\", \"[1]\")",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    // --- Department 4: Probability & Statistics (3 courses) ---
    CourseEntry {
        number: 24,
        slug: "probability-theory",
        dept: Department::ProbStats,
        title_en: "Probability Theory",
        title_tr: "Olasılık Teorisi",
        topics_en: "Combinatorics C(n,k)/P(n,k), PDF integrals, expectations",
        topics_tr: "Kombinatorik C(n,k)/P(n,k), yoğunluk integralleri, beklenen değer",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Combinations comb(52, 5)",
                label_tr: "Kombinasyon comb(52, 5)",
                code: "comb(52, 5)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Exp(1) PDF ∫_0^∞ exp(-x) dx",
                label_tr: "Üstel dağılım ∫_0^∞ exp(-x) dx",
                code: "integrate(exp(-x), x, 0, inf)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 25,
        slug: "mathematical-statistics",
        dept: Department::ProbStats,
        title_en: "Mathematical Statistics",
        title_tr: "Matematiksel İstatistik",
        topics_en: "Descriptive stats, Normal/t/χ² distributions, Z/t/χ² hypothesis tests, OLS regression",
        topics_tr: "Betimsel istatistik, Normal/t/χ² dağılımları, Z/t/χ² hipotez testleri, EKK regresyon",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "OLS linear regression [slope, b, R²]",
                label_tr: "EKK doğrusal regresyon [eğim, b, R²]",
                code: "linreg([1, 2, 3, 4], [3, 5, 7, 9])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "One-sample Student-t test",
                label_tr: "Tek örneklem Student-t testi",
                code: "t_test([10, 12, 11, 13, 12], 10)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 26,
        slug: "stochastic-processes",
        dept: Department::ProbStats,
        title_en: "Stochastic Processes",
        title_tr: "Raslantı Süreçleri",
        topics_en: "Exact Q Markov stationary πP=π, absorbing chains (N, B), exact M/M/1 & M/M/c queues",
        topics_tr: "Tam Q Markov durağan πP=π, soğuran zincirler (N, B), tam M/M/1 & M/M/c kuyrukları",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Exact Q Markov stationary distribution",
                label_tr: "Tam Q Markov durağan dağılımı",
                code: "markov_stationary([[1/2, 1/2], [1/4, 3/4]])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Exact M/M/1 queue metrics (λ=3, μ=5)",
                label_tr: "Tam M/M/1 kuyruk metrikleri (λ=3, μ=5)",
                code: "queue_mm1(3, 5)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    // --- Department 5: Applied Mathematics (8 courses) ---
    CourseEntry {
        number: 27,
        slug: "cryptography",
        dept: Department::AppliedMath,
        title_en: "Cryptography",
        title_tr: "Kriptografi",
        topics_en: "RSA fast modpow, modular inverses, primality, Diffie–Hellman, CRT",
        topics_tr: "RSA hızlı modüler üs, modüler ters, asallık, Diffie–Hellman, CRT",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "RSA modpow(2, 100, 1000000007)",
                label_tr: "RSA modpow(2, 100, 1000000007)",
                code: "modpow(2, 100, 1000000007)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Primality isprime(999983)",
                label_tr: "Asallık isprime(999983)",
                code: "isprime(999983)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 28,
        slug: "coding-theory",
        dept: Department::AppliedMath,
        title_en: "Coding Theory",
        title_tr: "Kodlama Teorisi",
        topics_en: "Hamming(7,4) encoding, 3-bit syndrome correction, linear code minimum distance d_min",
        topics_tr: "Hamming(7,4) kodlama, 3-bit sendrom hata düzeltme, doğrusal kod d_min ağırlığı",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Hamming(7,4) syndrome repair",
                label_tr: "Hamming(7,4) tek-bit onarım",
                code: "hamming_decode([0, 1, 1, 0, 1, 1, 1])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Hamming(7,4) encode [1,0,1,1]",
                label_tr: "Hamming(7,4) kodla [1,0,1,1]",
                code: "hamming_encode([1, 0, 1, 1])",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 29,
        slug: "numerical-analysis",
        dept: Department::AppliedMath,
        title_en: "Numerical Analysis",
        title_tr: "Nümerik Analiz",
        topics_en: "Bisection/Newton/Secant/Fixed-Point, exact Lagrange interpolation, Simpson & Gauss–Legendre",
        topics_tr: "İkiye bölme/Newton/Kiriş/Sabit nokta, tam Lagrange interpolasyonu, Simpson & Gauss–Legendre",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Newton √2: root_newton(x^2-2, x, 1.5)",
                label_tr: "Newton √2: root_newton(x^2-2, x, 1.5)",
                code: "root_newton(x^2 - 2, x, 1.5)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Exact Lagrange polynomial",
                label_tr: "Tam Lagrange polinomu",
                code: "interp_lagrange([0, 1, 2], [1, 2, 5], x)",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 30,
        slug: "linear-programming",
        dept: Department::AppliedMath,
        title_en: "Linear Programming",
        title_tr: "Lineer Programlama",
        topics_en: "Exact Q 2-Phase Simplex, dual shadow prices, Branch-and-Bound ILP, feasible polytopes",
        topics_tr: "Tam Q 2-Fazlı Simplex, dual gölge fiyatları, Dal-ve-Sınır ILP, uygun çokyüzlüler",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Exact Q LP Simplex + Dual",
                label_tr: "Tam Q LP Simplex + Dual",
                code: "lp_solve([3, 5], [[1, 0], [0, 2], [3, 2]], [4, 12, 18])",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Exact Integer LP (Branch & Bound)",
                label_tr: "Tam Tamsayılı LP (Dal-ve-Sınır)",
                code: "ilp_solve([1, 1], [[2, 2]], [5])",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 31,
        slug: "financial-mathematics",
        dept: Department::AppliedMath,
        title_en: "Financial Mathematics",
        title_tr: "Temel Finans Matematiği",
        topics_en: "NPV, IRR, fixed-payment amortization schedules, Black–Scholes Call/Put & Greeks",
        topics_tr: "NPV, IRR, kredi amortisman tabloları, Black–Scholes alım/satım ve Greek'ler",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Black–Scholes Call/Put & Greeks",
                label_tr: "Black–Scholes Fiyat & Greek'ler",
                code: "black_scholes(100, 100, 0.05, 0.2, 1)",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Internal Rate of Return IRR",
                label_tr: "İç Verim Oranı IRR",
                code: "irr([-100, 60, 60])",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
    CourseEntry {
        number: 32,
        slug: "computer-programming",
        dept: Department::AppliedMath,
        title_en: "Computer Programming",
        title_tr: "Bilgisayar Programlama",
        topics_en: "Deterministic verification via CLI --json, huge powers, modular math",
        topics_tr: "CLI --json deterministik doğrulama, dev üsler, modüler aritmetik",
        status: CourseStatus::Active,
        examples: &[CourseExample {
            label_en: "Zero-OOM tower 2^(2^30)",
            label_tr: "Sıfır bellek taşması 2^(2^30)",
            code: "2^(2^30)",
            action: CourseExampleAction::Worksheet,
        }],
    },
    CourseEntry {
        number: 33,
        slug: "computer-mathematics",
        dept: Department::AppliedMath,
        title_en: "Computer Applications in Math",
        title_tr: "Bilgisayarda Matematik Uygulamaları",
        topics_en: "2D CAS notebooks, LaTeX/Typst/SVG export, interactive graphing",
        topics_tr: "2D CAS defterleri, LaTeX/Typst/SVG dışa aktarım, etkileşimli grafik",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "Nested radical sqrt(3 + 2*sqrt(2))",
                label_tr: "İç içe kök sqrt(3 + 2*sqrt(2))",
                code: "sqrt(3 + 2*sqrt(2))",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Plot damped wave exp(-x/4)*sin(3*x)",
                label_tr: "Sönümlü dalga çiz",
                code: "exp(-x/4)*sin(3*x)",
                action: CourseExampleAction::Graph2D,
            },
        ],
    },
    CourseEntry {
        number: 34,
        slug: "scientific-computing-python",
        dept: Department::AppliedMath,
        title_en: "Scientific Computing & Physics Units",
        title_tr: "Bilimsel Hesaplama & Fizik Birimleri",
        topics_en: "Exact SI dimensional analysis, unit conversion, symbolic quadrature, linear algebra",
        topics_tr: "Tam SI boyutsal analiz, birim dönüştürme, sembolik integral, lineer cebir",
        status: CourseStatus::Active,
        examples: &[
            CourseExample {
                label_en: "SI convert 100 km/h → m/s",
                label_tr: "SI birim 100 km/h → m/s",
                code: "convert(100, \"km/h\", \"m/s\")",
                action: CourseExampleAction::Worksheet,
            },
            CourseExample {
                label_en: "Force 1 kN → kg*m/s^2",
                label_tr: "Kuvvet 1 kN → kg*m/s^2",
                code: "convert(1, \"kN\", \"kg*m/s^2\")",
                action: CourseExampleAction::Worksheet,
            },
        ],
    },
];

/// Filters [`COURSES`] by optional department and Turkish-aware search query.
pub(crate) fn filter_courses(dept: Option<Department>, query: &str) -> Vec<&'static CourseEntry> {
    let folded = fold_turkish_search(query.trim());
    COURSES
        .iter()
        .filter(|c| dept.is_none_or(|d| c.dept == d) && c.matches_query(&folded))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_covers_all_5_departments_and_34_courses_with_valid_examples() {
        assert_eq!(COURSES.len(), 34);
        assert!(
            COURSES.iter().all(|c| c.status == CourseStatus::Active),
            "all 34 undergraduate courses must be Active"
        );
        for (idx, c) in COURSES.iter().enumerate() {
            assert_eq!(usize::from(c.number), idx + 1);
            assert!(
                !c.examples.is_empty(),
                "course `{}` missing examples",
                c.slug
            );
        }
        for dept in Department::ALL {
            assert!(
                !filter_courses(Some(dept), "").is_empty(),
                "department {dept:?} has no courses"
            );
        }
        // Turkish-aware search hits expected courses cleanly.
        assert!(
            filter_courses(None, "sayilar")
                .iter()
                .any(|c| c.slug == "number-theory")
        );
        assert!(
            filter_courses(None, "kriptografi")
                .iter()
                .any(|c| c.slug == "cryptography")
        );
        assert!(
            filter_courses(None, "türev")
                .iter()
                .any(|c| c.slug == "analysis-2")
        );
        assert!(
            filter_courses(None, "kardioid").is_empty()
                || filter_courses(None, "geometri").len() >= 2
        );
    }
}
