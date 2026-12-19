//! Bilingual (EN/TR) Math Reference Catalog for the unified `Ctrl+K` Search/Command modal
//! and categorized 2D `MathView`-rendered Visual Keypad definitions.

use mathrix_proto::LangDto;

use crate::i18n::fold_turkish_search;
use crate::proofs_ui::ProofsTab;
use crate::solvers_ui::SolverTool;

/// Category filter tab inside the unified `Ctrl+K` Search / Reference modal.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum RefCategory {
    #[default]
    All,
    Algebra,
    Calculus,
    Matrix,
    NumberTheory,
    StatsUnits,
    Proofs,
    Commands,
}

impl RefCategory {
    pub(crate) const FILTER_TABS: [Self; 8] = [
        Self::All,
        Self::Algebra,
        Self::Calculus,
        Self::Matrix,
        Self::NumberTheory,
        Self::StatsUnits,
        Self::Proofs,
        Self::Commands,
    ];

    pub(crate) const REFERENCE_GROUPS: [Self; 6] = [
        Self::Algebra,
        Self::Calculus,
        Self::Matrix,
        Self::NumberTheory,
        Self::StatsUnits,
        Self::Proofs,
    ];

    pub(crate) const fn label(self, lang: LangDto) -> &'static str {
        match (self, lang) {
            (Self::All, LangDto::En) => "All",
            (Self::All, LangDto::Tr) => "Tümü",
            (Self::Algebra, LangDto::En) => "Algebra",
            (Self::Algebra, LangDto::Tr) => "Cebir",
            (Self::Calculus, LangDto::En) => "Calculus",
            (Self::Calculus, LangDto::Tr) => "Kalkülüs",
            (Self::Matrix, LangDto::En) => "Matrix",
            (Self::Matrix, LangDto::Tr) => "Matris",
            (Self::NumberTheory, LangDto::En) => "Numbers",
            (Self::NumberTheory, LangDto::Tr) => "Sayılar",
            (Self::StatsUnits, LangDto::En) => "Stats & Units",
            (Self::StatsUnits, LangDto::Tr) => "İst. & Birim",
            (Self::Proofs, LangDto::En) => "Proofs",
            (Self::Proofs, LangDto::Tr) => "İspatlar",
            (Self::Commands, LangDto::En) => "Commands",
            (Self::Commands, LangDto::Tr) => "Komutlar",
        }
    }
}

/// Interactive studio page/tool opened directly from a `Ctrl+K` reference card.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum InteractiveTarget {
    Solver(SolverTool),
    Proof(ProofsTab),
}

/// A single structured mathematical reference card shown inside the unified `Ctrl+K` search modal.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct MathReferenceEntry {
    pub(crate) id: &'static str,
    pub(crate) title_en: &'static str,
    pub(crate) title_tr: &'static str,
    pub(crate) syntax_badge: &'static str,
    /// Searchable EN + TR keywords (matched with Turkish-aware case folding).
    pub(crate) keywords: &'static str,
    /// Expression laid out as a real 2D formula via `MathView`.
    pub(crate) formula_code: &'static str,
    pub(crate) what_en: &'static str,
    pub(crate) what_tr: &'static str,
    pub(crate) usage_en: &'static str,
    pub(crate) usage_tr: &'static str,
    /// Fillable template containing `□` placeholder slots (navigable with `Tab` / `Shift+Tab`).
    pub(crate) template: &'static str,
    /// Concrete runnable example evaluated in one click.
    pub(crate) example: &'static str,
}

impl MathReferenceEntry {
    pub(crate) const fn title(&self, lang: LangDto) -> &'static str {
        match lang {
            LangDto::En => self.title_en,
            LangDto::Tr => self.title_tr,
        }
    }

    pub(crate) const fn what(&self, lang: LangDto) -> &'static str {
        match lang {
            LangDto::En => self.what_en,
            LangDto::Tr => self.what_tr,
        }
    }

    pub(crate) const fn usage(&self, lang: LangDto) -> &'static str {
        match lang {
            LangDto::En => self.usage_en,
            LangDto::Tr => self.usage_tr,
        }
    }

    /// Returns `true` if `folded_query` matches this entry's EN/TR title, syntax badge, keywords,
    /// or description.
    pub(crate) fn matches_folded(&self, folded_query: &str) -> bool {
        if folded_query.is_empty() {
            return true;
        }
        fold_turkish_search(self.title_en).contains(folded_query)
            || fold_turkish_search(self.title_tr).contains(folded_query)
            || fold_turkish_search(self.syntax_badge).contains(folded_query)
            || fold_turkish_search(self.keywords).contains(folded_query)
            || fold_turkish_search(self.what_en).contains(folded_query)
            || fold_turkish_search(self.what_tr).contains(folded_query)
            || fold_turkish_search(self.params_guide(LangDto::En)).contains(folded_query)
            || fold_turkish_search(self.params_guide(LangDto::Tr)).contains(folded_query)
    }

    /// Structured category for grouping and filtering in `Ctrl+K`.
    pub(crate) fn category(&self) -> RefCategory {
        match self.id {
            "derivative" | "second_derivative" | "limit" | "integral" | "definite_integral"
            | "dsolve" | "rk45" | "root_newton" | "frenet" | "residue" | "is_convex" => {
                RefCategory::Calculus
            }
            "matrix" | "det" | "inv" | "rref" | "eig" => RefCategory::Matrix,
            "isprime" | "factor" | "gcd" | "modpow" | "totient" | "crt" | "ec_mul"
            | "hamming_encode" => RefCategory::NumberTheory,
            "convert" | "lp_solve" | "black_scholes" | "linreg" | "markov_stationary" => {
                RefCategory::StatsUnits
            }
            "lebesgue_measure" | "topology_check" | "group_check" | "tautology" | "proof_check" => {
                RefCategory::Proofs
            }
            _ => RefCategory::Algebra,
        }
    }

    /// Explicit human-readable parameter breakdown surfaced in the `Ctrl+K` detail pane.
    pub(crate) fn params_guide(&self, lang: LangDto) -> &'static str {
        let tr = lang == LangDto::Tr;
        match (self.id, tr) {
            ("comb", false) => {
                "n = total distinct items (integer ≥ 0) · k = items chosen (0 ≤ k ≤ n)"
            }
            ("comb", true) => {
                "n = toplam eleman sayısı (tamsayı ≥ 0) · k = seçilen sayı (0 ≤ k ≤ n)"
            }
            ("perm", false) => "n = total distinct items · k = ordered slots filled (0 ≤ k ≤ n)",
            ("perm", true) => {
                "n = toplam eleman sayısı · k = sıralı seçilen eleman sayısı (0 ≤ k ≤ n)"
            }
            ("factorial", false) => "n = non-negative integer (e.g. 52!)",
            ("factorial", true) => "n = negatif olmayan tamsayı (örn. 52!)",
            ("derivative", false) => {
                "expr = expression to differentiate · var = differentiation variable (e.g. x)"
            }
            ("derivative", true) => "expr = türevi alınacak ifade · var = türev değişkeni (örn. x)",
            ("second_derivative", false) => {
                "expr = expression · var = variable · order = integer derivative order n ≥ 1"
            }
            ("second_derivative", true) => {
                "expr = ifade · var = değişken · order = türev mertebesi n ≥ 1"
            }
            ("sqrt", false) => {
                "x = radicand expression (simplified exactly with perfect-square extraction)"
            }
            ("sqrt", true) => "x = kök içi ifade (tam kareler çıkarılarak tam sadeleştirilir)",
            ("nthroot", false) => "n = root index (e.g. 3 for cube root) · x = radicand expression",
            ("nthroot", true) => "n = kök derecesi (küpkök için 3) · x = kök içi ifade",
            ("solve", false) => {
                "lhs = rhs — equation written directly (solved for its primary variable in ℝ or ℂ)"
            }
            ("solve", true) => {
                "sol = sağ — doğrudan denklem yazın (ℝ veya ℂ kümesinde otomatik çözülür)"
            }
            ("expand", false) => {
                "expr = product or binomial power to expand into canonical polynomial form"
            }
            ("expand", true) => {
                "expr = çarpım veya binom kuvveti (kanonik polinom biçimine açılır)"
            }
            ("abs", false) => "x = real/complex number or symbolic expression for |x|",
            ("abs", true) => "x = mutlak değeri alınacak sayı veya sembolik ifade |x|",
            ("log", false) => {
                "b = logarithm base (> 0, ≠ 1) · x = positive argument (omit b for base 10; use ln(x) for base e)"
            }
            ("log", true) => {
                "b = logaritma tabanı (> 0, ≠ 1) · x = argüman (10 tabanı için tek argüman, e tabanı için ln(x))"
            }
            ("polar", false) => {
                "r = f(theta) — radius as a function of angle θ (use polar_slope(f(theta), theta) for dy/dx)"
            }
            ("polar", true) => {
                "r = f(theta) — θ açısına bağlı yarıçap (teğet eğimi için polar_slope(f(theta), theta))"
            }
            ("trig", false) => {
                "x = angle in active Deg/Rad mode, or append explicit ° (e.g. sin(30°))"
            }
            ("trig", true) => "x = aktif Deg/Rad modunda açı veya açık ° sembolü (örn. sin(30°))",
            ("huge_pow", false) => {
                "a = base · b = exponent (automatically guards against OOM on huge towers)"
            }
            ("huge_pow", true) => {
                "a = taban · b = üs (dev kuvvetlerde bellek taşmasına karşı otomatik korumalı)"
            }
            ("limit", false) => {
                "expr = function · var = variable · point = target (or inf / -inf) · [dir] = optional plus/minus"
            }
            ("limit", true) => {
                "expr = fonksiyon · var = değişken · point = hedef nokta (veya inf) · [dir] = opsiyonel plus/minus"
            }
            ("isprime", false) => "n = integer to test deterministically (64-bit MR + BPSW)",
            ("isprime", true) => "n = asallığı deterministik sınanacak tamsayı",
            ("factor", false) => "n = integer to decompose into prime powers",
            ("factor", true) => "n = asal çarpanlarına ayrılacak tamsayı",
            ("gcd", false) => {
                "a, b = integers for greatest common divisor (also lcm(a, b), egcd(a, b))"
            }
            ("gcd", true) => "a, b = EBOB alınacak tamsayılar (ayrıca lcm(a, b), egcd(a, b))",
            ("modpow", false) => {
                "base = a · exp = non-negative exponent e · modulus = m > 0  ⇒  a^e mod m"
            }
            ("modpow", true) => "taban = a · üs = e ≥ 0 · mod = m > 0  ⇒  a^e mod m",
            ("totient", false) => {
                "n = positive integer for Euler's φ(n) (count of k ≤ n coprime to n)"
            }
            ("totient", true) => "n = pozitif tamsayı — n ile aralarında asal k ≤ n sayısı φ(n)",
            ("crt", false) => {
                "r1, m1, r2, m2 = remainders & moduli for x ≡ r1 (mod m1) and x ≡ r2 (mod m2)"
            }
            ("crt", true) => {
                "r1, m1, r2, m2 = x ≡ r1 (mod m1) ve x ≡ r2 (mod m2) kalan ve modülleri"
            }
            ("integral", false) => "expr = integrand · var = integration variable (e.g. x)",
            ("integral", true) => {
                "expr = integrali alınacak ifade · var = integral değişkeni (örn. x)"
            }
            ("definite_integral", false) => {
                "expr = integrand · var = variable · a = lower bound · b = upper bound (supports ±inf)"
            }
            ("definite_integral", true) => {
                "expr = ifade · var = değişken · a = alt sınır · b = üst sınır (±inf destekli)"
            }
            ("matrix", false) => {
                "[[r1c1, r1c2], [r2c1, r2c2]] = row-major nested brackets (exact rational entries supported)"
            }
            ("matrix", true) => {
                "[[s1k1, s1k2], [s2k1, s2k2]] = satır bazlı iç içe köşeli parantezler (tam kesir destekli)"
            }
            ("det", false) => "A = square n×n matrix (exact fraction-free rational determinant)",
            ("det", true) => {
                "A = kare n×n matris (sıfır yuvarlama hatalı tam rasyonel determinant)"
            }
            ("inv", false) => "A = invertible square n×n matrix (det(A) ≠ 0)",
            ("inv", true) => "A = tersinir kare n×n matris (det(A) ≠ 0)",
            ("rref", false) => "A = any m×n matrix to reduce to exact Reduced Row Echelon Form",
            ("rref", true) => "A = herhangi bir m×n matris (tam indirgenmiş satır basamak biçimi)",
            ("eig", false) => {
                "A = square matrix (exact algebraic roots for 2×2; Francis QR for n×n in ℝ/ℂ)"
            }
            ("eig", true) => {
                "A = kare matris (2×2 için tam cebirsel kökler; n×n için ℝ/ℂ Francis QR)"
            }
            ("convert", false) => {
                "val = numeric value · \"from\" = source unit string · \"to\" = target unit string (e.g. \"km/h\", \"m/s\")"
            }
            ("convert", true) => {
                "val = sayısal değer · \"from\" = kaynak birim · \"to\" = hedef birim (örn. \"km/h\", \"m/s\")"
            }
            ("dsolve", false) => {
                "eq = ODE using y', y'' · dep = y · indep = x · [IVPs] = optional y(0)=1, y'(0)=0"
            }
            ("dsolve", true) => {
                "eq = y', y'' içeren ODE · dep = y · indep = x · [IVP] = opsiyonel y(0)=1, y'(0)=0"
            }
            ("rk45", false) => {
                "f(x,y) = slope dy/dx · x, y = vars · x0 = start · y0 = initial value · x1 = target x"
            }
            ("rk45", true) => {
                "f(x,y) = dy/dx eğimi · x, y = değişkenler · x0 = başlangıç · y0 = başlangıç değeri · x1 = hedef"
            }
            ("root_newton", false) => {
                "f(x) = function · x = variable · x0 = initial guess for Newton–Raphson"
            }
            ("root_newton", true) => {
                "f(x) = fonksiyon · x = değişken · x0 = Newton–Raphson başlangıç tahmini"
            }
            ("lp_solve", false) => {
                "c = objective coeffs [c1, c2] · A = constraint matrix · b = RHS bounds (maximizes c·x, A·x ≤ b, x ≥ 0)"
            }
            ("lp_solve", true) => {
                "c = amaç katsayıları [c1, c2] · A = kısıt matrisi · b = sağ taraf sınırları (c·x maks, A·x ≤ b, x ≥ 0)"
            }
            ("black_scholes", false) => {
                "S = spot price · K = strike · r = risk-free rate · sigma = volatility · T = years to maturity"
            }
            ("black_scholes", true) => {
                "S = spot fiyat · K = kullanım fiyatı · r = risksiz faiz · sigma = oynaklık · T = vade (yıl)"
            }
            ("frenet", false) => "[x(t), y(t), z(t)] = 3D space curve vector · t = curve parameter",
            ("frenet", true) => {
                "[x(t), y(t), z(t)] = 3B uzay eğrisi vektörü · t = eğri parametresi"
            }
            ("residue", false) => {
                "f(z) = complex function · z = complex variable · z0 = isolated pole point"
            }
            ("residue", true) => {
                "f(z) = kompleks fonksiyon · z = kompleks değişken · z0 = izole kutup noktası"
            }
            ("ec_mul", false) => {
                "p = prime modulus · a, b = curve y² = x³ + ax + b · x, y = point P · k = scalar multiplier"
            }
            ("ec_mul", true) => {
                "p = asal modül · a, b = y² = x³ + ax + b katsayıları · x, y = P noktası · k = skaler çarpan"
            }
            ("hamming_encode", false) => {
                "[b0, b1, b2, b3] = 4 binary data bits (0 or 1) encoded into a 7-bit Hamming(7,4) codeword"
            }
            ("hamming_encode", true) => {
                "[b0, b1, b2, b3] = 4 ikili veri biti (0 veya 1) — 7-bitlik Hamming(7,4) kod sözcüğü üretir"
            }
            ("lebesgue_measure", false) => {
                "\"set\" = 1D real set string: \"[0, 1] U [2, 3]\", \"cantor\", \"fat_cantor(1/3)\", \"harmonic\", \"Q\", \"R\\\\Q\""
            }
            ("lebesgue_measure", true) => {
                "\"küme\" = 1B gerçel küme: \"[0, 1] U [2, 3]\", \"cantor\", \"fat_cantor(1/3)\", \"harmonic\", \"Q\", \"R\\\\Q\""
            }
            ("topology_check", false) => {
                "n = |X| base set size (ground set X = {0, 1, ..., n−1}) · \"opens\" = family τ of open subsets (e.g. \"[[], [1], [0, 1]]\")"
            }
            ("topology_check", true) => {
                "n = |X| taban küme boyutu (X = {0, 1, ..., n−1}) · \"opens\" = açık kümeler ailesi τ (örn. \"[[], [1], [0, 1]]\")"
            }
            ("group_check", false) => {
                "table = n×n Cayley multiplication table with entries in 0..n−1 (for rings: ring_check(add_table, mul_table))"
            }
            ("group_check", true) => {
                "tablo = 0..n−1 elemanlı n×n Cayley çarpım tablosu (halkalar için: ring_check(toplama, çarpma))"
            }
            ("tautology", false) => {
                "\"formula\" = propositional logic expression using & (AND), | (OR), ! (NOT), -> (implies), <-> (iff)"
            }
            ("tautology", true) => {
                "\"formül\" = & (VE), | (VEYA), ! (DEĞİL), -> (ise), <-> (ancak) içeren önerme mantığı ifadesi"
            }
            ("proof_check", false) => {
                "[\"step1\", \"step2\", ...] = chained equalities/inequalities, induction (\"base:\", \"step:\"), or \"eps_delta: ...\""
            }
            ("proof_check", true) => {
                "[\"adım1\", \"adım2\", ...] = zincirli eşitlik/eşitsizlik, tümevarım (\"base:\", \"step:\") veya \"eps_delta: ...\""
            }
            ("linreg", false) => {
                "xs = predictor data vector [x1, ..., xn] · ys = response vector [y1, ..., yn] (same length ≥ 2)"
            }
            ("linreg", true) => {
                "xs = bağımsız veri vektörü [x1, ..., xn] · ys = bağımlı vektör [y1, ..., yn] (eşit uzunluk ≥ 2)"
            }
            ("markov_stationary", false) => {
                "P = n×n row-stochastic transition matrix (each row sums to 1)"
            }
            ("markov_stationary", true) => {
                "P = n×n satır-stokastik geçiş matrisi (her satırın toplamı 1)"
            }
            ("is_convex", false) => {
                "f = scalar function · var = variable x (or vector [x, y] for Hessian convexity check)"
            }
            ("is_convex", true) => {
                "f = skaler fonksiyon · var = değişken x (veya Hessian dışbükeylik testi için [x, y])"
            }
            ("triangle_solve", false) => {
                "\"kind\" = \"SSS\" | \"SAS\" | \"ASA\" | \"AAS\" | \"SSA\" · p1, p2, p3 = 3 given sides/angles in order"
            }
            ("triangle_solve", true) => {
                "\"tür\" = \"SSS\" | \"SAS\" | \"ASA\" | \"AAS\" | \"SSA\" · p1, p2, p3 = sırayla verilen 3 kenar/açı"
            }
            (_, false) => "Fill in each □ placeholder slot (press Tab to cycle slots).",
            (_, true) => "Her □ kutusunu doldurun (kutular arasında Tab ile gezebilirsiniz).",
        }
    }

    /// Optional 1-click deep link from `Ctrl+K` straight into the matching `Solvers` or `Proofs` UI.
    pub(crate) fn interactive_target(&self) -> Option<InteractiveTarget> {
        match self.id {
            "solve" | "abs" | "expand" => Some(InteractiveTarget::Solver(SolverTool::Equation)),
            "triangle_solve" => Some(InteractiveTarget::Solver(SolverTool::Triangle)),
            "matrix" | "det" | "inv" | "rref" | "eig" => {
                Some(InteractiveTarget::Solver(SolverTool::Matrix))
            }
            "convert" => Some(InteractiveTarget::Solver(SolverTool::Units)),
            "derivative" | "second_derivative" | "integral" | "definite_integral" | "limit"
            | "dsolve" | "rk45" => Some(InteractiveTarget::Solver(SolverTool::CalculusOde)),
            "isprime" | "factor" | "gcd" | "modpow" | "totient" | "crt" | "linreg" => {
                Some(InteractiveTarget::Solver(SolverTool::NumberStats))
            }
            "proof_check" | "tautology" => Some(InteractiveTarget::Proof(ProofsTab::Verifier)),
            "topology_check" => Some(InteractiveTarget::Proof(ProofsTab::Topology)),
            "lebesgue_measure" => Some(InteractiveTarget::Proof(ProofsTab::SigmaMeasure)),
            "group_check" => Some(InteractiveTarget::Proof(ProofsTab::GroupsRings)),
            _ => None,
        }
    }
}

/// Complete bilingual Math Reference catalog surfaced in unified `Ctrl+K` Search.
pub(crate) const MATH_REFERENCE: &[MathReferenceEntry] = &[
    MathReferenceEntry {
        id: "comb",
        title_en: "Combination — C(n, k)",
        title_tr: "Kombinasyon — C(n, k)",
        syntax_badge: "comb(n, k)",
        keywords: "combination kombinasyon ncr binomial binom choose secme seçme alt kume küme olasilik olasılık",
        formula_code: "n! / (k! * (n - k)!)",
        what_en: "Counts the number of unordered ways to choose k elements from n distinct items, computed as an exact arbitrary-precision integer.",
        what_tr: "n farklı eleman arasından sırasız k eleman seçmenin kaç farklı yolu olduğunu tam (sınırsız basamaklı) tamsayı olarak hesaplar.",
        usage_en: "Type comb(n, k) (aliases: ncr(n, k), binomial(n, k)). Press Tab to jump between □ slots.",
        usage_tr: "comb(n, k) yazın (alternatif: ncr(n, k), binomial(n, k)). □ kutuları arasında Tab ile geçebilirsiniz.",
        template: "comb(□, □)",
        example: "comb(10, 3)",
    },
    MathReferenceEntry {
        id: "perm",
        title_en: "Permutation — P(n, k)",
        title_tr: "Permütasyon — P(n, k)",
        syntax_badge: "perm(n, k)",
        keywords: "permutation permutasyon permütasyon npr ordered arrangement siralama sıralama dizilis diziliş",
        formula_code: "n! / (n - k)!",
        what_en: "Counts the number of ordered arrangements of k elements chosen from n distinct items as an exact integer.",
        what_tr: "n farklı elemandan seçilen k elemanın kaç farklı şekilde sıralanabileceğini tam tamsayı olarak hesaplar.",
        usage_en: "Type perm(n, k) (alias: npr(n, k)) with non-negative integers n and k.",
        usage_tr: "Negatif olmayan tamsayılarla perm(n, k) (veya npr(n, k)) yazın.",
        template: "perm(□, □)",
        example: "perm(10, 3)",
    },
    MathReferenceEntry {
        id: "factorial",
        title_en: "Factorial — n!",
        title_tr: "Faktöriyel — n!",
        syntax_badge: "n!",
        keywords: "factorial faktoriyel faktöriyel bang carpim çarpım n!",
        formula_code: "n! = n * (n - 1) * 1",
        what_en: "Computes the exact product 1 · 2 · … · n for non-negative integers with built-in OOM protection.",
        what_tr: "Negatif olmayan tamsayılar için 1 · 2 · … · n çarpımını bellek korumasıyla tam olarak hesaplar.",
        usage_en: "Write n! or factorial(n). Example: 10! → 3,628,800.",
        usage_tr: "n! veya factorial(n) yazın. Örnek: 10! → 3,628,800.",
        template: "□!",
        example: "10!",
    },
    MathReferenceEntry {
        id: "derivative",
        title_en: "Symbolic Derivative — d/dx",
        title_tr: "Sembolik Türev — d/dx",
        syntax_badge: "diff(f, x)",
        keywords: "derivative turev türev diff differentiate calculus analiz egim eğim chain product quotient",
        formula_code: "(d)/(dx) * f(x)",
        what_en: "Computes the exact rule-based symbolic derivative with traceable EN/TR step-by-step explanations.",
        what_tr: "Kural tabanlı tam sembolik türevi adım adım Türkçe/İngilizce açıklamalarla hesaplar.",
        usage_en: "Type diff(expr, var) or diff(expr, var, n) for the n-th derivative.",
        usage_tr: "diff(ifade, değişken) veya n. türev için diff(ifade, değişken, n) yazın.",
        template: "diff(□, x)",
        example: "diff(x^3 * sin(x), x)",
    },
    MathReferenceEntry {
        id: "second_derivative",
        title_en: "Higher-Order Derivative — d²/dx²",
        title_tr: "Yüksek Mertebeden Türev — d²/dx²",
        syntax_badge: "diff(f, x, n)",
        keywords: "second derivative ikinci turev türev higher order curvature bukeylik büküm",
        formula_code: "(d^2)/(dx^2) * f(x)",
        what_en: "Differentiates an expression n times with respect to a variable, simplifying after each pass.",
        what_tr: "Bir ifadenin bir değişkene göre n. mertebeden sembolik türevini her adımda sadeleştirerek hesaplar.",
        usage_en: "Pass the derivative order as the 3rd argument: diff(expr, x, 2).",
        usage_tr: "Türev mertebesini 3. parametre olarak verin: diff(ifade, x, 2).",
        template: "diff(□, x, 2)",
        example: "diff(x^4 + sin(x), x, 2)",
    },
    MathReferenceEntry {
        id: "sqrt",
        title_en: "Square Root & Radical Simplification",
        title_tr: "Karekök ve Köklü Sadeleştirme",
        syntax_badge: "sqrt(x)",
        keywords: "square root karekok karekök radical koklu köklü sqrt denest rationalize",
        formula_code: "sqrt(a + b*sqrt(c))",
        what_en: "Extracts perfect squares, rationalizes denominators, denests nested radicals, and prints 20 guaranteed decimal digits.",
        what_tr: "Tam kare çarpanları çıkarır, paydayı rasyonelleştirir, iç içe kökleri sadeleştirir ve 20 kesin ondalık basamak üretir.",
        usage_en: "Type sqrt(x) or √x. Example: sqrt(8) + 2 → 2 + 2√2.",
        usage_tr: "sqrt(x) veya √x yazın. Örnek: sqrt(8) + 2 → 2 + 2√2.",
        template: "sqrt(□)",
        example: "sqrt(8) + 2",
    },
    MathReferenceEntry {
        id: "nthroot",
        title_en: "Cube Root & n-th Root",
        title_tr: "Küpkök ve n. Dereceden Kök",
        syntax_badge: "nthroot(n, x)",
        keywords: "nthroot cbrt cube root kupkok küpkök n-th root dereceden kok kök",
        formula_code: "nthroot(n, x)",
        what_en: "Represents and simplifies general n-th roots (and cube roots via cbrt(x)) in exact form.",
        what_tr: "Genel n. dereceden kökleri (ve cbrt(x) ile küpkökleri) tam sembolik biçimde gösterir ve sadeleştirir.",
        usage_en: "Type nthroot(n, x) or cbrt(x). First argument is the root index n.",
        usage_tr: "nthroot(n, x) veya cbrt(x) yazın. İlk argüman kök derecesi n'dir.",
        template: "nthroot(□, □)",
        example: "nthroot(3, 27)",
    },
    MathReferenceEntry {
        id: "solve",
        title_en: "Solve Equation — Exact Roots",
        title_tr: "Denklem Çöz — Tam Kökler",
        syntax_badge: "lhs = rhs",
        keywords: "solve equation denklem coz çöz quadratic linear kok kök roots discriminant",
        formula_code: "a*x^2 + b*x + c = 0",
        what_en: "Finds exact real or complex (ℂ) roots for linear, quadratic, factored, biquadratic, rational, radical, and absolute-value equations with extraneous-root checks.",
        what_tr: "Doğrusal, ikinci derece, çarpanlı, rasyonel, köklü ve mutlak değerli denklemlerin tam gerçel/kompleks (ℂ) köklerini yabancı kök doğrulamasıyla bulur.",
        usage_en: "Enter any equation directly (e.g. x^2 - 4*x + 2 = 0) and press Enter — MathRix classifies and solves it automatically.",
        usage_tr: "Herhangi bir denklemi doğrudan yazın (örn. x^2 - 4*x + 2 = 0) ve Enter'a basın; MathRix otomatik sınıflandırıp çözer.",
        template: "□ = 0",
        example: "x^2 - 4*x + 2 = 0",
    },
    MathReferenceEntry {
        id: "expand",
        title_en: "Expand Polynomial / Binomial",
        title_tr: "Açılım — Polinom & Binom",
        syntax_badge: "expand(expr)",
        keywords: "expand acilim açılım distribute binomial polynomial polinom carpma çarpma",
        formula_code: "(a + b)^n",
        what_en: "Distributes products and expands integer powers of sums into descending-degree canonical polynomial form.",
        what_tr: "Çarpımları dağıtır ve toplamların tamsayı kuvvetlerini azalan dereceli polinom biçimine açar.",
        usage_en: "Wrap any expression in expand(...) or click the Expand chip on any worksheet card.",
        usage_tr: "İfadeyi expand(...) içine alın veya herhangi bir kartta 'Aç' çipine tıklayın.",
        template: "expand(□)",
        example: "expand((x + 2)^3)",
    },
    MathReferenceEntry {
        id: "abs",
        title_en: "Absolute Value — |x|",
        title_tr: "Mutlak Değer — |x|",
        syntax_badge: "abs(x)",
        keywords: "absolute value mutlak deger değer modulus norm abs |x|",
        formula_code: "abs(x)",
        what_en: "Computes exact magnitude and solves absolute-value equations using verified sign case splits.",
        what_tr: "Tam mutlak değer hesaplar ve mutlak değerli denklemleri işaret durumlarına ayırarak çözer.",
        usage_en: "Write abs(expr). Example: abs(2*x - 3) = 5.",
        usage_tr: "abs(ifade) yazın. Örnek: abs(2*x - 3) = 5.",
        template: "abs(□)",
        example: "abs(2*x - 3) = 5",
    },
    MathReferenceEntry {
        id: "log",
        title_en: "Logarithms — ln(x) & log(b, x)",
        title_tr: "Logaritma — ln(x) ve log(b, x)",
        syntax_badge: "log(b, x)",
        keywords: "logarithm logaritma ln log10 base taban natural dogal doğal exp",
        formula_code: "log(b, x) = ln(x) / ln(b)",
        what_en: "Evaluates exact rational powers of logarithms (e.g. log(2, 64) = 6, ln(e^5) = 5) and high-precision ball decimals.",
        what_tr: "Tam logaritmik kuvvetleri (örn. log(2, 64) = 6, ln(e^5) = 5) ve yüksek hassasiyetli kesin ondalıkları hesaplar.",
        usage_en: "Use ln(x) for natural log, log(x) for base 10, or log(base, x) for any custom base.",
        usage_tr: "Doğal logaritma için ln(x), 10 tabanı için log(x), özel taban için log(taban, x) kullanın.",
        template: "log(□, □)",
        example: "log(2, 64)",
    },
    MathReferenceEntry {
        id: "polar",
        title_en: "Polar Curves & Tangent Slope",
        title_tr: "Kutupsal Eğriler ve Teğet Eğimi",
        syntax_badge: "r = f(theta)",
        keywords: "polar kutupsal cardioid kardioid rose theta aci açı slope egim eğim dy/dx plot grafik",
        formula_code: "r = 1 + cos(theta)",
        what_en: "Plots 2D polar curves (including negative r(θ) loops) and computes exact parametric tangent slope dy/dx.",
        what_tr: "Negatif r(θ) kolları dahil 2D kutupsal eğrileri çizer ve tam parametrik teğet eğimini (dy/dx) hesaplar.",
        usage_en: "Type r = f(theta) to plot immediately, or polar_slope(f(theta), theta) for exact dy/dx.",
        usage_tr: "Hemen çizmek için r = f(theta), tam eğim için polar_slope(f(theta), theta) yazın.",
        template: "r = □",
        example: "r = 1 + cos(theta)",
    },
    MathReferenceEntry {
        id: "trig",
        title_en: "Exact Trigonometry — Degrees & Radians",
        title_tr: "Tam Trigonometri — Derece ve Radyan",
        syntax_badge: "sin(x), cos(x), tan(x)",
        keywords: "trigonometry trigonometri sin cos tan degree derece radian radyan angle aci açı",
        formula_code: "sin(x)^2 + cos(x)^2 = 1",
        what_en: "Returns exact radical forms on the π/12 (15°) grid and respects Deg/Rad mode as well as explicit ° symbols.",
        what_tr: "π/12 (15°) ızgarasında tam köklü sonuçlar üretir; Deg/Rad modunu ve açık ° işaretini gözetir.",
        usage_en: "Type sin(30°), cos(pi/4), or tan(60°). Explicit ° works cleanly in both Deg and Rad modes.",
        usage_tr: "sin(30°), cos(pi/4) veya tan(60°) yazın. Açık ° işareti hem Deg hem Rad modunda doğru çalışır.",
        template: "sin(□)",
        example: "sin(15°)",
    },
    MathReferenceEntry {
        id: "huge_pow",
        title_en: "Large Powers & Zero-OOM Size Guard",
        title_tr: "Büyük Kuvvetler ve Sıfır Bellek Taşması",
        syntax_badge: "a^b",
        keywords: "power us üs exponent large number buyuk sayi büyük sayı oom size estimate",
        formula_code: "2^(2^30)",
        what_en: "Computes exact arbitrary-precision powers and automatically switches to an exact digit-count & leading-digits card when a power would exceed safe RAM limits.",
        what_tr: "Sınırsız basamaklı tam kuvvetleri hesaplar; güvenli bellek sınırını aşacak dev kuvvetlerde çökmeden kesin basamak sayısı ve ilk basamakları gösterir.",
        usage_en: "Type a^b using ^. Example: 2^(2^30) reports 323,228,497 digits instantaneously.",
        usage_tr: "^ ile a^b yazın. Örnek: 2^(2^30) anında 323.228.497 basamak bilgisini verir.",
        template: "(□)^(□)",
        example: "2^(2^30)",
    },
    MathReferenceEntry {
        id: "limit",
        title_en: "Symbolic Limit — lim",
        title_tr: "Sembolik Limit — lim",
        syntax_badge: "limit(f, x, a[, dir])",
        keywords: "limit lim lhopital l'hopital belirsizlik indeterminate series seri yaklasim yaklaşım sonsuz inf one-sided",
        formula_code: "limit(sin(x)/x, x, 0) = 1",
        what_en: "Evaluates exact two-sided, one-sided (+ / -), and infinite limits across all 7 indeterminate forms (0/0, ∞/∞, 0·∞, ∞−∞, 1^∞, 0^0, ∞^0) using Puiseux series, asymptotic dominance, and L'Hôpital's rule.",
        what_tr: "Puiseux serisi, asimptotik baskınlık ve L'Hôpital kuralıyla 7 belirsizlik biçiminin tamamında iki taraflı, tek taraflı (+ / -) ve sonsuz limitleri tam olarak hesaplar.",
        usage_en: "Type limit(expr, x, point) or limit(expr, x, point, \"+\") / \"-\". Example: limit((1 + 1/x)^x, x, inf) → e.",
        usage_tr: "limit(ifade, x, nokta) veya tek taraflı için limit(ifade, x, nokta, \"+\") / \"-\" yazın. Örnek: limit((1 + 1/x)^x, x, inf) → e.",
        template: "limit(□, x, □)",
        example: "limit(sin(x)/x, x, 0)",
    },
    MathReferenceEntry {
        id: "isprime",
        title_en: "Primality Test — isprime(n)",
        title_tr: "Asallık Testi — isprime(n)",
        syntax_badge: "isprime(n)",
        keywords: "prime asal primality asallik asallık miller rabin bpsw number theory sayilar teorisi sayılar",
        formula_code: "isprime(n)",
        what_en: "Tests exact primality for arbitrary-precision integers using deterministic 64-bit Miller–Rabin and BPSW + 25-base strong pseudoprime verification.",
        what_tr: "Sınırsız basamaklı tamsayılar için 64-bit deterministik Miller–Rabin ve BPSW ile tam asallık testi yapar.",
        usage_en: "Type isprime(n) or click the Is Prime? chip on any integer card.",
        usage_tr: "isprime(n) yazın veya herhangi bir tamsayı kartında 'Asal mı?' çipine tıklayın.",
        template: "isprime(□)",
        example: "isprime(999983)",
    },
    MathReferenceEntry {
        id: "factor",
        title_en: "Prime Factorization — factor(n)",
        title_tr: "Asal Çarpanlara Ayırma — factor(n)",
        syntax_badge: "factor(n)",
        keywords: "factor prime factorization asal carpan çarpan carpanlara ayir ayır pollard rho brent",
        formula_code: "factor(360) = 2^3 * 3^2 * 5",
        what_en: "Decomposes an integer into its canonical prime-power factorization using trial division and Brent–Pollard Rho.",
        what_tr: "Bir tamsayıyı deneme bölmesi ve Brent–Pollard Rho algoritmasıyla asal kuvvet çarpımına ayırır.",
        usage_en: "Type factor(n) or click Prime Factors on any integer card. Example: factor(1729) → 7·13·19.",
        usage_tr: "factor(n) yazın veya tamsayı kartında 'Asal çarpanlar' çipine tıklayın. Örnek: factor(1729) → 7·13·19.",
        template: "factor(□)",
        example: "factor(1729)",
    },
    MathReferenceEntry {
        id: "gcd",
        title_en: "GCD, LCM & Extended Euclidean — gcd / lcm / egcd",
        title_tr: "EBOB, EKOK ve Genişletilmiş Öklid — gcd / lcm / egcd",
        syntax_badge: "gcd(a, b)",
        keywords: "gcd lcm egcd ebob ekok obeb okek euclid oklid öklid bezout bézout divisor bolen bölen",
        formula_code: "gcd(a, b)",
        what_en: "Computes exact greatest common divisor (gcd), least common multiple (lcm), and Bézout coefficients (egcd returning [g, x, y] with a·x + b·y = g).",
        what_tr: "Tam en büyük ortak bölen (gcd), en küçük ortak kat (lcm) ve Bézout katsayılarını (a·x + b·y = g sağlayan egcd) hesaplar.",
        usage_en: "Type gcd(a, b, ...), lcm(a, b, ...), or egcd(a, b).",
        usage_tr: "gcd(a, b, ...), lcm(a, b, ...) veya egcd(a, b) yazın.",
        template: "gcd(□, □)",
        example: "gcd(240, 46)",
    },
    MathReferenceEntry {
        id: "modpow",
        title_en: "Modular Exponentiation & Inverse — modpow / modinv",
        title_tr: "Modüler Üs ve Ters — modpow / modinv",
        syntax_badge: "modpow(a, e, m)",
        keywords: "modpow modinv modular moduler modüler rsa crypto kriptografi inverse ters exponent us üs",
        formula_code: "modpow(a, e, m)",
        what_en: "Computes fast binary modular powers a^e mod m (2048-bit+ RSA-ready) and modular multiplicative inverses modinv(a, m).",
        what_tr: "Hızlı ikili kare-alma ile 2048-bit+ RSA uyumlu modüler üs a^e mod m ve modüler ters modinv(a, m) hesaplar.",
        usage_en: "Type modpow(base, exp, modulus) or modinv(a, modulus). Returns undefined if gcd(a, m) ≠ 1.",
        usage_tr: "modpow(taban, üs, mod) veya modinv(a, mod) yazın. gcd(a, m) ≠ 1 ise tanımsız döner.",
        template: "modpow(□, □, □)",
        example: "modpow(2, 100, 1000000007)",
    },
    MathReferenceEntry {
        id: "totient",
        title_en: "Euler's Totient — φ(n)",
        title_tr: "Euler Totient Fonksiyonu — φ(n)",
        syntax_badge: "totient(n)",
        keywords: "totient phi euler coprime aralarinda asal aralarında asal number theory sayilar teorisi",
        formula_code: "phi(n) = totient(n)",
        what_en: "Counts the positive integers up to n that are coprime to n using the prime-power product formula.",
        what_tr: "n'den küçük ve n ile aralarında asal pozitif tamsayıların sayısını asal çarpan formülüyle hesaplar.",
        usage_en: "Type totient(n) or phi(n), or click the φ(n) Totient chip on any integer card.",
        usage_tr: "totient(n) veya phi(n) yazın ya da tamsayı kartında 'φ(n) Totient' çipine tıklayın.",
        template: "totient(□)",
        example: "totient(360)",
    },
    MathReferenceEntry {
        id: "crt",
        title_en: "Chinese Remainder Theorem — crt",
        title_tr: "Çin Kalan Teoremi — crt",
        syntax_badge: "crt(a1, m1, a2, m2)",
        keywords: "crt chinese remainder cin kalan çin kalan congruence denklik moduler modüler jacobi",
        formula_code: "crt(a_1, m_1, a_2, m_2)",
        what_en: "Solves the system x ≡ a₁ (mod m₁) and x ≡ a₂ (mod m₂) for the canonical least non-negative solution modulo lcm(m₁, m₂).",
        what_tr: "x ≡ a₁ (mod m₁) ve x ≡ a₂ (mod m₂) denklik sisteminin lcm(m₁, m₂) modülündeki en küçük negatif olmayan çözümünü bulur.",
        usage_en: "Type crt(a1, m1, a2, m2). Returns undefined when no solution exists.",
        usage_tr: "crt(a1, m1, a2, m2) yazın. Çözüm yoksa tanımsız döner.",
        template: "crt(□, □, □, □)",
        example: "crt(2, 3, 3, 5)",
    },
    MathReferenceEntry {
        id: "integral",
        title_en: "Indefinite Integral — ∫ f(x) dx",
        title_tr: "Belirsiz İntegral — ∫ f(x) dx",
        syntax_badge: "integrate(f, x)",
        keywords: "integral belirsiz integral indefinite antiderivative ilkel ters turev türev integrate int rubi u-sub ibp kismi kısmi",
        formula_code: "integrate(x^2, x) = x^3 / 3",
        what_en: "Computes exact symbolic antiderivatives via Rubi Phase 1 rules: linearity, power, elementary trig/hyperbolic/inverse-trig, u-substitution, LIATE/cyclic integration by parts, and partial fractions.",
        what_tr: "Doğrusallık, kuvvet, temel trigonometrik/hiperbolik/ters-trigonometrik kurallar, u-dönüşümü, kısmi integrasyon (LIATE/döngüsel) ve basit kesirlerle tam belirsiz integral hesaplar.",
        usage_en: "Type integrate(expr, x) or int(expr, x). Example: integrate(x * exp(x^2), x) → exp(x²)/2.",
        usage_tr: "integrate(ifade, x) veya int(ifade, x) yazın. Örnek: integrate(x * exp(x^2), x) → exp(x²)/2.",
        template: "integrate(□, x)",
        example: "integrate(x * exp(x^2), x)",
    },
    MathReferenceEntry {
        id: "definite_integral",
        title_en: "Definite & Improper Integral — ∫ₐᵇ f(x) dx",
        title_tr: "Belirli & Genelleştirilmiş İntegral — ∫ₐᵇ f(x) dx",
        syntax_badge: "integrate(f, x, a, b)",
        keywords: "definite integral belirli integral genellestirilmis genelleştirilmiş improper newton leibniz alan area pole kutup inf",
        formula_code: "integrate(1/(1 + x^2), x, 0, inf) = pi/2",
        what_en: "Evaluates definite and improper (±∞) integrals via Newton–Leibniz and symbolic boundary limits, with mandatory interior pole detection so divergent integrals never fabricate finite values.",
        what_tr: "Newton–Leibniz ve sembolik sınır limitleriyle belirli ve genelleştirilmiş (±∞) integralleri hesaplar; aralık içi kutup denetimiyle ıraksak integrallerde sahte sonlu sonuç üretmez.",
        usage_en: "Type integrate(expr, x, a, b) or int(expr, x, a, b). Use inf / -inf for improper limits.",
        usage_tr: "integrate(ifade, x, a, b) veya int(ifade, x, a, b) yazın. Sonsuz sınırlar için inf / -inf kullanın.",
        template: "integrate(□, x, □, □)",
        example: "integrate(1/(1 + x^2), x, 0, inf)",
    },
    MathReferenceEntry {
        id: "matrix",
        title_en: "Matrix & Vector — [[a, b], [c, d]]",
        title_tr: "Matris ve Vektör — [[a, b], [c, d]]",
        syntax_badge: "[[a, b], [c, d]]",
        keywords: "matrix matris vector vektor vektör linear algebra lineer cebir array grid dot cross norm",
        formula_code: "[[a, b], [c, d]]",
        what_en: "Constructs an exact 2D matrix or 1D vector supporting exact rational addition, multiplication, integer powers, transpose, dot, cross, and Euclidean norm.",
        what_tr: "Tam rasyonel toplama, çarpma, tamsayı üsleri, transpoz, iç/dış çarpım ve Öklid normu destekleyen 2D matris veya 1D vektör oluşturur.",
        usage_en: "Write rows inside brackets: [[1, 2], [3, 4]] or vectors [1, 2, 3]. Use A^(-1) for exact inverse.",
        usage_tr: "Satırları köşeli parantezle yazın: [[1, 2], [3, 4]] veya vektör [1, 2, 3]. Tam ters için A^(-1) kullanın.",
        template: "[[□, □], [□, □]]",
        example: "[[1, 2], [3, 4]] * [[2, 0], [1, 3]]",
    },
    MathReferenceEntry {
        id: "det",
        title_en: "Matrix Determinant — det(A)",
        title_tr: "Matris Determinantı — det(A)",
        syntax_badge: "det(A)",
        keywords: "determinant det matrix matris singular tekil hilbert exact linear algebra lineer cebir",
        formula_code: "det([[a, b], [c, d]]) = a*d - b*c",
        what_en: "Computes the exact rational determinant via fraction-preserving elimination with zero rounding error (even on ill-conditioned Hilbert matrices).",
        what_tr: "Kesir korumalı tam rasyonel eleme ile sıfır yuvarlama hatasıyla (Hilbert matrisleri dahil) determinant hesaplar.",
        usage_en: "Type det([[1, 2], [3, 4]]). Works on exact rational and 2×2/3×3 symbolic matrices.",
        usage_tr: "det([[1, 2], [3, 4]]) yazın. Tam rasyonel ve 2×2/3×3 sembolik matrislerde çalışır.",
        template: "det(□)",
        example: "det([[1, 2], [3, 4]])",
    },
    MathReferenceEntry {
        id: "inv",
        title_en: "Matrix Inverse — inv(A) / A⁻¹",
        title_tr: "Matris Tersi — inv(A) / A⁻¹",
        syntax_badge: "inv(A)",
        keywords: "inverse ters inv matrix matris nonsingular gauss jordan linear algebra lineer cebir",
        formula_code: "inv([[a, b], [c, d]])",
        what_en: "Computes the exact rational matrix inverse via Gauss–Jordan elimination on [A | I]; returns undefined if A is singular.",
        what_tr: "[A | I] üzerinde Gauss–Jordan elemesiyle tam rasyonel matris tersini hesaplar; tekil matriste undefined döndürür.",
        usage_en: "Type inv(A) or A^(-1). Example: inv([[1, 2], [3, 4]]) → [[-2, 1], [3/2, -1/2]].",
        usage_tr: "inv(A) veya A^(-1) yazın. Örnek: inv([[1, 2], [3, 4]]) → [[-2, 1], [3/2, -1/2]].",
        template: "inv(□)",
        example: "inv([[1, 2], [3, 4]])",
    },
    MathReferenceEntry {
        id: "rref",
        title_en: "Reduced Row Echelon Form — rref(A)",
        title_tr: "İndirgenmiş Satır Basamak Formu — rref(A)",
        syntax_badge: "rref(A)",
        keywords: "rref gauss jordan echelon basamak rank nullspace matsolve linear system doğrusal sistem",
        formula_code: "rref([[1, 2, 3], [4, 5, 6]])",
        what_en: "Reduces any rectangular matrix to exact rational Reduced Row Echelon Form using Gauss–Jordan elimination.",
        what_tr: "Herhangi bir dikdörtgen matrisi Gauss–Jordan elemesiyle tam rasyonel indirgenmiş satır basamak formuna getirir.",
        usage_en: "Type rref(A), rank(A), nullspace(A), or matsolve(A, b) for exact linear systems.",
        usage_tr: "rref(A), rank(A), nullspace(A) veya doğrusal sistemler için matsolve(A, b) yazın.",
        template: "rref(□)",
        example: "rref([[1, 2, 3], [4, 5, 6]])",
    },
    MathReferenceEntry {
        id: "eig",
        title_en: "Eigenvalues — eig(A)",
        title_tr: "Özdeğerler — eig(A)",
        syntax_badge: "eig(A)",
        keywords: "eigenvalues ozdeger özdeğer eig spectrum spektrum lu qr svd decomposition ayrıştırma",
        formula_code: "eig([[2, 1], [1, 2]])",
        what_en: "Computes exact algebraic eigenvalues for 2×2 matrices and stable Francis QR eigenvalues for general n×n matrices (respecting ℝ / ℂ domain mode).",
        what_tr: "2×2 matrisler için tam cebirsel özdeğerleri, genel n×n matrisler için kararlı Francis QR özdeğerlerini (ℝ / ℂ moduna uyumlu) hesaplar.",
        usage_en: "Type eig(A) (also supports lu(A), qr(A), svd(A)). Switch to ℂ mode for complex conjugate pairs.",
        usage_tr: "eig(A) yazın (lu(A), qr(A), svd(A) de desteklenir). Karmaşık eşlenik özdeğerler için ℂ moduna geçin.",
        template: "eig(□)",
        example: "eig([[2, 1], [1, 2]])",
    },
    MathReferenceEntry {
        id: "convert",
        title_en: "SI Unit Conversion — convert(v, from, to)",
        title_tr: "SI Birim Dönüştürme — convert(v, kaynak, hedef)",
        syntax_badge: "convert(v, \"m\", \"ft\")",
        keywords: "unit birim convert donustur dönüştür si dimensional analysis boyutsal analiz physics fizik km/h m/s kN celsius kelvin",
        formula_code: "convert(100, \"km/h\", \"m/s\")",
        what_en: "Performs exact 2019-SI dimensional analysis and unit conversion across length, mass, time, force, pressure, energy, power, frequency, angles, compound units, and affine temperatures (K/°C/°F).",
        what_tr: "Uzunluk, kütle, zaman, kuvvet, basınç, enerji, güç, frekans, açı, bileşik birimler ve sıcaklıklar (K/°C/°F) arasında 2019 SI tanımlarıyla boyut denetimli tam dönüşüm yapar.",
        usage_en: "Type convert(value, \"from\", \"to\"). Incompatible dimensions (e.g. \"m\" to \"kg\") return a clear dimensional error.",
        usage_tr: "convert(değer, \"kaynak\", \"hedef\") yazın. Uyumsuz boyutlarda (örn. \"m\" → \"kg\") açık boyut hatası verir.",
        template: "convert(□, \"m\", \"ft\")",
        example: "convert(100, \"km/h\", \"m/s\")",
    },
    MathReferenceEntry {
        id: "dsolve",
        title_en: "Symbolic ODE Solver — dsolve(eq, y, x)",
        title_tr: "Sembolik Diferansiyel Denklem — dsolve(eq, y, x)",
        syntax_badge: "dsolve(y' = k*y, y, x)",
        keywords: "ode diferansiyel denklem differential equation dsolve ivp baslangic başlangıç deger değer separable ayrilabilir linear dogrusal harmonic oscillator salinici",
        formula_code: "dsolve(y'' + y = 0, y, x)",
        what_en: "Solves 1st-order separable (including logistic), 1st-order linear (integrating factor), and 2nd-order constant-coefficient linear ODEs (distinct real, repeated, complex conjugate roots) plus initial conditions y(x0)=y0, y'(x0)=v0.",
        what_tr: "1. mertebe ayrılabilir (lojistik dahil), 1. mertebe doğrusal (integrasyon çarpanı) ve 2. mertebe sabit katsayılı doğrusal ODE'leri (reel, çift katlı, karmaşık kökler) başlangıç koşullarıyla çözer.",
        usage_en: "Type dsolve(y' = k*y, y, x) or add IVPs: dsolve(y'' + y = 0, y, x, y(0) = 1, y'(0) = 0). Prime notation y', y'' and diff(y, x) both work.",
        usage_tr: "dsolve(y' = k*y, y, x) yazın veya başlangıç koşulu ekleyin: dsolve(y'' + y = 0, y, x, y(0) = 1, y'(0) = 0). Hem y', y'' hem diff(y, x) desteklenir.",
        template: "dsolve(□, y, x)",
        example: "dsolve(y'' + 2*y' + 5*y = 0, y, x, y(0) = 1, y'(0) = 1)",
    },
    MathReferenceEntry {
        id: "rk45",
        title_en: "Numerical ODE Integrator — Dormand–Prince RK45",
        title_tr: "Sayısal ODE Çözücü — Dormand–Prince RK45",
        syntax_badge: "rk45(rhs, x, y, x0, y0, x1)",
        keywords: "rk45 runge kutta dormand prince numerical ode sayisal sayısal integral trajectory yorunge yörünge rocket roket",
        formula_code: "rk45(y*(1 - y), x, y, 0, 1/3, 2)",
        what_en: "Integrates dy/dx = rhs(x, y) numerically from (x0, y0) to x1 using the adaptive 5(4) Dormand–Prince RK45 method with strict error control and cancellation guards.",
        what_tr: "dy/dx = rhs(x, y) denklemini (x0, y0) noktasından x1'e uyarlamalı 5(4) Dormand–Prince RK45 yöntemiyle yüksek doğrulukta sayısal olarak integre eder.",
        usage_en: "Type rk45(rhs, x, y, x0, y0, x1). Example: rk45(y*(1 - y), x, y, 0, 1/3, 2).",
        usage_tr: "rk45(rhs, x, y, x0, y0, x1) yazın. Örnek: rk45(y*(1 - y), x, y, 0, 1/3, 2).",
        template: "rk45(□, x, y, 0, 1, 2)",
        example: "rk45(y*(1 - y), x, y, 0, 1/3, 2)",
    },
    MathReferenceEntry {
        id: "root_newton",
        title_en: "Numerical Root Finding — root_newton / root_bisect",
        title_tr: "Sayısal Kök Bulma — root_newton / root_bisect",
        syntax_badge: "root_newton(expr, x, x0)",
        keywords: "newton raphson bisect secant fixed point root kok kök numerik nümerik sayisal sayısal",
        formula_code: "root_newton(x^2 - 2, x, 1.5)",
        what_en: "Finds numerical roots via quadratically convergent Newton–Raphson (using automatic symbolic derivatives), bracketed bisection, secant, or fixed-point iteration.",
        what_tr: "Otomatik sembolik türev kullanan Newton–Raphson, ikiye bölme (root_bisect), kiriş (root_secant) veya sabit nokta yinelemesiyle sayısal kök bulur.",
        usage_en: "Type root_newton(x^2 - 2, x, 1.5) or root_bisect(x^2 - 2, x, 1, 2). Quadrature: quad_simpson(x^3, x, 0, 2, 20), quad_gauss(x^4, x, 0, 1, 3).",
        usage_tr: "root_newton(x^2 - 2, x, 1.5) veya root_bisect(x^2 - 2, x, 1, 2) yazın. Sayısal integral: quad_simpson, quad_gauss.",
        template: "root_newton(□, x, 1)",
        example: "root_newton(x^2 - 2, x, 1.5)",
    },
    MathReferenceEntry {
        id: "lp_solve",
        title_en: "Exact Rational Linear Programming — lp_solve / ilp_solve",
        title_tr: "Tam Rasyonel Doğrusal Programlama — lp_solve / ilp_solve",
        syntax_badge: "lp_solve(c, A, b)",
        keywords: "lp ilp simplex linear programming dogrusal doğrusal programlama dual optimizasyon optimization",
        formula_code: "lp_solve([3, 5], [[1, 0], [0, 2], [3, 2]], [4, 12, 18])",
        what_en: "Maximizes c^T x subject to A x <= b, x >= 0 over exact rationals Q via 2-Phase Simplex (returning optimum, primal x*, and dual shadow prices y*). Use ilp_solve for integer solutions.",
        what_tr: "A x <= b, x >= 0 altında c^T x hedefini sıfır yuvarlama hatasıyla tam Q üzerinde maksimize eder (optimum, primal x*, dual y*). Tamsayılı çözüm için ilp_solve kullanın.",
        usage_en: "Type lp_solve([3, 5], [[1, 0], [0, 2], [3, 2]], [4, 12, 18]) or ilp_solve([1, 1], [[2, 2]], [5]).",
        usage_tr: "lp_solve([3, 5], [[1, 0], [0, 2], [3, 2]], [4, 12, 18]) veya ilp_solve([1, 1], [[2, 2]], [5]) yazın.",
        template: "lp_solve([3, 5], [[1, 0], [0, 2], [3, 2]], [4, 12, 18])",
        example: "lp_solve([3, 5], [[1, 0], [0, 2], [3, 2]], [4, 12, 18])",
    },
    MathReferenceEntry {
        id: "black_scholes",
        title_en: "Financial Math — black_scholes / npv / irr / amortize",
        title_tr: "Finans Matematiği — black_scholes / npv / irr / amortize",
        syntax_badge: "black_scholes(S, K, r, sigma, T)",
        keywords: "black scholes option opsiyon finans finance npv irr amortize greeks delta gamma vega",
        formula_code: "black_scholes(100, 100, 0.05, 0.2, 1)",
        what_en: "Computes European Call/Put prices and analytical Greeks (Delta, Gamma, Theta, Vega) via Black–Scholes, alongside NPV, IRR, and loan amortization schedules.",
        what_tr: "Black–Scholes ile Avrupa alım/satım opsiyon fiyatlarını ve analitik Greek'leri (Δ, Γ, Θ, Vega) hesaplar; NPV, IRR ve amortisman destekler.",
        usage_en: "Type black_scholes(100, 100, 0.05, 0.2, 1), irr([-100, 110]), npv(0.1, [-100, 60, 60]), or amortize(10000, 0.01, 12).",
        usage_tr: "black_scholes(100, 100, 0.05, 0.2, 1), irr([-100, 110]), npv(0.1, [-100, 60, 60]) veya amortize(10000, 0.01, 12) yazın.",
        template: "black_scholes(100, 100, 0.05, 0.2, 1)",
        example: "black_scholes(100, 100, 0.05, 0.2, 1)",
    },
    MathReferenceEntry {
        id: "frenet",
        title_en: "Differential Geometry — frenet / surface_curvature",
        title_tr: "Diferansiyel Geometri — frenet / surface_curvature",
        syntax_badge: "frenet([x(t), y(t), z(t)], t)",
        keywords: "frenet serret curvature egrilik eğrilik torsion burulma surface yuzey yüzey gauss mean diferansiyel geometri",
        formula_code: "frenet([cos(t), sin(t), t], t)",
        what_en: "Computes exact symbolic curvature κ(t), torsion τ(t), and the (T, N, B) Frenet triad for 3D space curves; surface_curvature computes I/II Fundamental Forms and Gauss/Mean curvatures.",
        what_tr: "3B uzay eğrileri için tam sembolik eğrilik κ(t), burulma τ(t) ve (T, N, B) Frenet çatısını; surface_curvature ile I/II Temel Formları ve Gauss/Ortalama eğriliklerini hesaplar.",
        usage_en: "Type frenet([cos(t), sin(t), t], t) or surface_curvature([u, v, u*v], u, v).",
        usage_tr: "frenet([cos(t), sin(t), t], t) veya surface_curvature([u, v, u*v], u, v) yazın.",
        template: "frenet([cos(t), sin(t), t], t)",
        example: "frenet([cos(t), sin(t), t], t)",
    },
    MathReferenceEntry {
        id: "residue",
        title_en: "Complex Residue — residue(expr, z, z0)",
        title_tr: "Karmaşık Kalıntı — residue(expr, z, z0)",
        syntax_badge: "residue(f(z), z, z0)",
        keywords: "residue kalinti kalıntı rezidu rezidü complex kompleks pole kutup laurent cauchy",
        formula_code: "residue(sin(z)/z^4, z, 0)",
        what_en: "Computes the exact complex residue Res(f, z0) at simple or higher-order isolated poles using algebraic cancellation and Laurent derivative limits.",
        what_tr: "Basit ve yüksek mertebeli izole kutuplarda tam karmaşık kalıntı Res(f, z0) değerini hesaplar.",
        usage_en: "Type residue(sin(z)/z^4, z, 0) or residue(1/(z^2 + 1), z, i).",
        usage_tr: "residue(sin(z)/z^4, z, 0) veya residue(1/(z^2 + 1), z, i) yazın.",
        template: "residue(□, z, 0)",
        example: "residue(sin(z)/z^4, z, 0)",
    },
    MathReferenceEntry {
        id: "ec_mul",
        title_en: "Elliptic Curves & Crypto — ec_mul / dh_exchange / aes_sbox",
        title_tr: "Eliptik Eğriler & Kriptografi — ec_mul / dh_exchange / aes_sbox",
        syntax_badge: "ec_mul(p, a, b, k, x, y)",
        keywords: "elliptic eliptik curve egri eğri ec_add ec_mul ec_points aes sbox gf diffie hellman lfsr kripto crypto",
        formula_code: "ec_mul(17, 2, 2, 2, 5, 1)",
        what_en: "Computes exact point addition/multiplication and group order on E(F_p): y² ≡ x³ + ax + b (mod p), plus Diffie–Hellman, FIPS-197 AES S-Box, GF(2^8) multiplication, and LFSR.",
        what_tr: "E(F_p): y² ≡ x³ + ax + b (mod p) üzerinde tam nokta toplama/skaler çarpma, grup mertebesi, Diffie–Hellman, AES S-Box, GF(2^8) ve LFSR hesaplar.",
        usage_en: "Type ec_mul(17, 2, 2, 2, 5, 1), ec_points(17, 2, 2), dh_exchange(23, 5, 6, 15), or aes_sbox(83).",
        usage_tr: "ec_mul(17, 2, 2, 2, 5, 1), ec_points(17, 2, 2), dh_exchange(23, 5, 6, 15) veya aes_sbox(83) yazın.",
        template: "ec_mul(17, 2, 2, □, 5, 1)",
        example: "ec_mul(17, 2, 2, 2, 5, 1)",
    },
    MathReferenceEntry {
        id: "hamming_encode",
        title_en: "Coding Theory — hamming_encode / hamming_decode / linear_code_weight",
        title_tr: "Kodlama Teorisi — hamming_encode / hamming_decode / linear_code_weight",
        syntax_badge: "hamming_encode([1, 0, 1, 1])",
        keywords: "hamming encode decode syndrome sendrom coding kodlama linear code distance weight d_min",
        formula_code: "hamming_decode([0, 1, 1, 0, 1, 1, 1])",
        what_en: "Encodes/decodes Hamming(7,4) single-error-correcting codewords with syndrome localization, and computes exact minimum Hamming distance d_min for binary generator matrices.",
        what_tr: "Hamming(7,4) tek-bit hata düzeltmeli kodlama/sendrom çözme yapar ve ikili üreteç matrislerinin tam minimum Hamming uzaklığı d_min değerini bulur.",
        usage_en: "Type hamming_encode([1, 0, 1, 1]), hamming_decode([0, 1, 1, 0, 1, 1, 1]), or linear_code_weight(G).",
        usage_tr: "hamming_encode([1, 0, 1, 1]), hamming_decode([0, 1, 1, 0, 1, 1, 1]) veya linear_code_weight(G) yazın.",
        template: "hamming_encode([1, 0, 1, 1])",
        example: "hamming_decode([0, 1, 1, 0, 1, 1, 1])",
    },
    MathReferenceEntry {
        id: "lebesgue_measure",
        title_en: "Real Analysis — lebesgue_measure / set_classify",
        title_tr: "Reel Analiz — lebesgue_measure / set_classify",
        syntax_badge: "lebesgue_measure(\"fat_cantor(1/3)\")",
        keywords: "lebesgue measure olcu ölçü cantor fat_cantor harmonic borel f_sigma g_delta compact open closed",
        formula_code: "lebesgue_measure(S) = 1 - alpha",
        what_en: "Computes exact 1D Lebesgue measure m(A) and topological/Borel/Baire classification for intervals, unions/complements, {1/n}, Q, R\\Q, Z, Cantor, and fat Cantor sets C_α.",
        what_tr: "Aralıklar, birleşimler, {1/n}, Q, R\\Q, Z, Cantor ve kalın Cantor kümeleri C_α için tam 1B Lebesgue ölçüsü ve topolojik/Borel sınıflandırması yapar.",
        usage_en: "Type lebesgue_measure(\"fat_cantor(1/3)\") or set_classify(\"harmonic\").",
        usage_tr: "lebesgue_measure(\"fat_cantor(1/3)\") veya set_classify(\"harmonic\") yazın.",
        template: "lebesgue_measure(\"□\")",
        example: "lebesgue_measure(\"fat_cantor(1/3)\")",
    },
    MathReferenceEntry {
        id: "topology_check",
        title_en: "Finite Topology & σ-Algebras — topology_check / sigma_algebra_generate",
        title_tr: "Sonlu Topoloji & σ-Cebirler — topology_check / sigma_algebra_generate",
        syntax_badge: "topology_check(n, opens)",
        keywords: "topology topoloji closure interior boundary hausdorff t0 t1 t2 sigma algebra atom bitmask",
        formula_code: "topology_check(n, tau)",
        what_en: "Verifies finite topology axioms (with concrete union/intersection counterexamples), separation axioms T0–T4, interior/closure/boundary, and minimal-atom σ-algebras up to |X|=62.",
        what_tr: "Sonlu topoloji aksiyomlarını (somut karşı-örnekli), T0–T4 ayırma aksiyomlarını, iç/kapanış/sınır operatörlerini ve minimal-atom σ-cebirlerini hesaplar.",
        usage_en: "Type topology_check(2, \"[[], [1], [0, 1]]\") or sigma_algebra_generate(20, \"[[0,1,2], [2,3,4]]\").",
        usage_tr: "topology_check(2, \"[[], [1], [0, 1]]\") veya sigma_algebra_generate(20, \"[[0,1,2], [2,3,4]]\") yazın.",
        template: "topology_check(□, \"[[], [0], [0, 1]]\")",
        example: "topology_check(2, \"[[], [1], [0, 1]]\")",
    },
    MathReferenceEntry {
        id: "group_check",
        title_en: "Abstract Algebra — group_check / ring_check",
        title_tr: "Soyut Cebir — group_check / ring_check",
        syntax_badge: "group_check(table)",
        keywords: "group grup ring halka field cisim cayley abelian subgroup normal ideal zero divisor",
        formula_code: "group_check(T)",
        what_en: "Verifies finite group and ring/field Cayley tables (returning concrete (a, b, c) counterexamples on failure), computing element orders, subgroups, normal subgroups, units, and zero divisors.",
        what_tr: "Sonlu grup ve halka/cisim Cayley tablolarını doğrular (ihlalde (a, b, c) karşı-örneğiyle), eleman mertebelerini, alt grupları, birimleri ve sıfır bölenleri hesaplar.",
        usage_en: "Type group_check([[0,1,2],[1,2,0],[2,0,1]]) or ring_check(AddTable, MulTable).",
        usage_tr: "group_check([[0,1,2],[1,2,0],[2,0,1]]) veya ring_check(Toplama, Çarpma) yazın.",
        template: "group_check([[0, 1], [1, 0]])",
        example: "group_check([[0, 1, 2], [1, 2, 0], [2, 0, 1]])",
    },
    MathReferenceEntry {
        id: "tautology",
        title_en: "Propositional Logic — tautology / sat / truth_table",
        title_tr: "Önermeler Mantığı — tautology / sat / truth_table",
        syntax_badge: "tautology(formula)",
        keywords: "logic mantik mantık tautology totoloji sat truth table dogruluk doğruluk tablosu implies iff",
        formula_code: "tautology(P)",
        what_en: "Computes exact truth tables, tautology proofs (with falsifying counterexamples), and SAT models for formulas with &, |, !, ->, <->.",
        what_tr: "&, |, !, ->, <-> bağlaçlı önermeler için kesin doğruluk tablosu, totoloji (yanlışlayıcı karşı-örnekli) ve SAT çözümü üretir.",
        usage_en: "Type tautology(\"(p -> q) <-> (!p | q)\"), sat(\"p & !q\"), or truth_table(\"p -> q\").",
        usage_tr: "tautology(\"(p -> q) <-> (!p | q)\"), sat(\"p & !q\") veya truth_table(\"p -> q\") yazın.",
        template: "tautology(\"□\")",
        example: "tautology(\"(p -> q) <-> (!p | q)\")",
    },
    MathReferenceEntry {
        id: "proof_check",
        title_en: "Proof Engine — decide / proof_check / lean_emit",
        title_tr: "İspat Motoru — decide / proof_check / lean_emit",
        syntax_badge: "proof_check(steps)",
        keywords: "proof ispat decide prove notebook kanit kanıt counterexample karsi ornek karşı örnek lean lean4 eps delta",
        formula_code: "decide(P)",
        what_en: "Zero-false-positive Layer 1 decision engine (Proven / Refuted + counterexample / Unknown), Layer 2 line-by-line proof checker (chains, induction, ε-δ), and Lean 4 theorem exporter/LSP bridge.",
        what_tr: "Sıfır yanlış pozitifli Katman 1 karar motoru, satır satır Katman 2 ispat defteri doğrulayıcısı (zincir, tümevarım, ε-δ) ve Lean 4 teorem aktarıcı/LSP köprüsü.",
        usage_en: "Type decide(\"x^2 + 1 > 0\"), proof_check([\"x^2 - 2*x + 2\", \"(x - 1)^2 + 1\", \">= 1\"]), or lean_emit(\"2 + 2 = 4\").",
        usage_tr: "decide(\"x^2 + 1 > 0\"), proof_check([\"x^2 - 2*x + 2\", \"(x - 1)^2 + 1\", \">= 1\"]) veya lean_emit(\"2 + 2 = 4\") yazın.",
        template: "decide(\"□\")",
        example: "proof_check([\"x^2 - 2*x + 2\", \"(x - 1)^2 + 1\", \">= 1\"])",
    },
    MathReferenceEntry {
        id: "linreg",
        title_en: "Statistics & Hypothesis Tests — linreg / t_test / normal_cdf",
        title_tr: "İstatistik & Hipotez Testleri — linreg / t_test / normal_cdf",
        syntax_badge: "linreg(xs, ys)",
        keywords: "statistics istatistik mean variance stddev median quantile cov corr linreg regresyon normal binom poisson chi2 t_test z_test",
        formula_code: "linreg(x, y)",
        what_en: "Computes descriptive statistics, OLS linear regression [slope, intercept, R²], Normal/Binomial/Poisson/Exp/χ²/Student-t distributions, and Z/t/χ² hypothesis tests.",
        what_tr: "Betimsel istatistik, EKK doğrusal regresyon [eğim, kesişim, R²], Normal/Binom/Poisson/Üstel/χ²/t dağılımları ve Z/t/χ² hipotez testlerini hesaplar.",
        usage_en: "Type linreg([1,2,3,4], [3,5,7,9]), t_test([10,12,11,13,12], 10), or normal_cdf(1.96).",
        usage_tr: "linreg([1,2,3,4], [3,5,7,9]), t_test([10,12,11,13,12], 10) veya normal_cdf(1.96) yazın.",
        template: "linreg([□, □], [□, □])",
        example: "linreg([1, 2, 3, 4], [3, 5, 7, 9])",
    },
    MathReferenceEntry {
        id: "markov_stationary",
        title_en: "Stochastic Processes — markov_stationary / markov_absorbing / queue_mm1",
        title_tr: "Raslantı Süreçleri — markov_stationary / markov_absorbing / queue_mm1",
        syntax_badge: "markov_stationary(P)",
        keywords: "markov stationary duragan durağan absorbing soguran soğuran queue kuyruk mm1 mmc erlang stochastic",
        formula_code: "pi * P = pi",
        what_en: "Solves exact rational Q Markov stationary distributions πP = π, absorbing chain fundamental matrices N=(I-Q)⁻¹ and B=NR, plus exact M/M/1 and M/M/c Erlang-C queues.",
        what_tr: "Tam rasyonel Q Markov durağan dağılımları πP = π, soğuran zincir matrisleri N ve B ile tam M/M/1 ve M/M/c Erlang-C kuyruk metriklerini hesaplar.",
        usage_en: "Type markov_stationary([[1/2, 1/2], [1/4, 3/4]]) or queue_mm1(3, 5).",
        usage_tr: "markov_stationary([[1/2, 1/2], [1/4, 3/4]]) veya queue_mm1(3, 5) yazın.",
        template: "markov_stationary([[1/2, 1/2], [1/4, 3/4]])",
        example: "markov_stationary([[1/2, 1/2], [1/4, 3/4]])",
    },
    MathReferenceEntry {
        id: "is_convex",
        title_en: "Convex Analysis & PDEs — is_convex / pde_heat_1d / pde_laplace_2d",
        title_tr: "Konveks Analiz & PDE — is_convex / pde_heat_1d / pde_laplace_2d",
        syntax_badge: "is_convex(f, x)",
        keywords: "convex konveks hessian psd pde heat isi ısı wave dalga laplace cfl",
        formula_code: "is_convex(x^4 + x^2, x)",
        what_en: "Verifies 1D/N-D convexity via symbolic f''(x) and Hessian PSD checks (with concrete counterexamples), and solves CFL-checked 1D heat/wave and 2D Laplace PDEs.",
        what_tr: "1B f''(x) ve NB Hessian PSD konvekslik kontrolü (karşı-örnekli) yapar; CFL denetimli 1B ısı/dalga ve 2B Laplace PDE ızgaralarını çözer.",
        usage_en: "Type is_convex(x^4 + x^2 + 1, x), pde_heat_1d(0.1, 1, 20, 0.005, 20, sin(pi*x), x), or pde_laplace_2d(10, 10, 100, 0, 0, 0).",
        usage_tr: "is_convex(x^4 + x^2 + 1, x), pde_heat_1d(0.1, 1, 20, 0.005, 20, sin(pi*x), x) veya pde_laplace_2d(10, 10, 100, 0, 0, 0) yazın.",
        template: "is_convex(□, x)",
        example: "is_convex(x^4 + x^2 + 1, x)",
    },
    MathReferenceEntry {
        id: "triangle_solve",
        title_en: "Geometry Solver — triangle_solve / geom_solve",
        title_tr: "Geometri Çözücü — triangle_solve / geom_solve",
        syntax_badge: "triangle_solve(\"SSS\", 3, 4, 5)",
        keywords: "triangle ucgen üçgen sss sas asa aas ssa geom constraint levenberg marquardt inradius circumradius",
        formula_code: "triangle_solve(SSS, a, b, c)",
        what_en: "Solves SSS, SAS, ASA, AAS, and ambiguous two-solution SSA triangles (sides, angles, area, perimeter, inradius, circumradius) plus 2D/3D Levenberg–Marquardt geometric constraints.",
        what_tr: "SSS, SAS, ASA, AAS ve iki çözümlü SSA üçgenlerini (kenar, açı, alan, çevre, iç/dış teğet yarıçap) ve 2B/3B Levenberg–Marquardt geometri kısıtlarını çözer.",
        usage_en: "Type triangle_solve(\"SSS\", 3, 4, 5) or geom_solve(pts, constraints).",
        usage_tr: "triangle_solve(\"SSS\", 3, 4, 5) veya geom_solve(noktalar, kisitlar) yazın.",
        template: "triangle_solve(\"SSS\", □, □, □)",
        example: "triangle_solve(\"SSS\", 3, 4, 5)",
    },
];

/// Searches [`MATH_REFERENCE`] using Turkish-aware case folding.
pub(crate) fn search_math_reference(query: &str) -> Vec<&'static MathReferenceEntry> {
    search_math_reference_by_category(query, RefCategory::All)
}

/// Searches [`MATH_REFERENCE`] filtered by [`RefCategory`] using Turkish-aware case folding.
pub(crate) fn search_math_reference_by_category(
    query: &str,
    cat: RefCategory,
) -> Vec<&'static MathReferenceEntry> {
    if cat == RefCategory::Commands {
        return Vec::new();
    }
    let folded = fold_turkish_search(query.trim());
    MATH_REFERENCE
        .iter()
        .filter(|entry| {
            (cat == RefCategory::All || entry.category() == cat) && entry.matches_folded(&folded)
        })
        .collect()
}

/// Category tab inside the Microsoft Mathematics 4.0-style left collapsible 2D visual keypad.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum KeypadTab {
    #[default]
    Basic,
    Trig,
    Calculus,
    Matrix,
    NtStat,
    LogicSet,
}

impl KeypadTab {
    pub(crate) const ALL: [Self; 6] = [
        Self::Basic,
        Self::Trig,
        Self::Calculus,
        Self::Matrix,
        Self::NtStat,
        Self::LogicSet,
    ];

    pub(crate) const fn label(self, lang: LangDto) -> &'static str {
        match (self, lang) {
            (Self::Basic, LangDto::En) => "Basic",
            (Self::Basic, LangDto::Tr) => "Temel",
            (Self::Trig, LangDto::En) => "Trig",
            (Self::Trig, LangDto::Tr) => "Trigo",
            (Self::Calculus, LangDto::En) => "Calc",
            (Self::Calculus, LangDto::Tr) => "Kalkülüs",
            (Self::Matrix, LangDto::En) => "Matrix",
            (Self::Matrix, LangDto::Tr) => "Matris",
            (Self::NtStat, LangDto::En) => "NT / Stat",
            (Self::NtStat, LangDto::Tr) => "Sayı / İst",
            (Self::LogicSet, LangDto::En) => "Logic / Set",
            (Self::LogicSet, LangDto::Tr) => "Mantık",
        }
    }

    pub(crate) const fn keys(self) -> &'static [KeypadKey] {
        match self {
            Self::Basic => BASIC_KEYS,
            Self::Trig => TRIG_KEYS,
            Self::Calculus => CALCULUS_KEYS,
            Self::Matrix => MATRIX_KEYS,
            Self::NtStat => NT_STAT_KEYS,
            Self::LogicSet => LOGIC_SET_KEYS,
        }
    }
}

/// Visual rendering mode on a keypad keycap face.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeypadFace {
    /// Parsed and laid out as a full `STIX Two Math` 2D [`mathrix_mathlayout::MathBox`].
    Math2D(&'static str),
    /// Direct embedded `STIX Two Math` glyph(s) for bare digits, binary operators, and connectives.
    Symbol(&'static str),
}

/// Grid column width inside the 284 px left keypad sidebar (`4-col`, `3-col`, or `2-col`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeypadWidth {
    /// 4-column compact calculator tile (`59 px`) for digits & core binary operators.
    Compact,
    /// 3-column standard mathematical keycap (`81 px`).
    Standard,
    /// 2-column wide formula keycap (`124 px`) for multi-slot templates like `∫_□^□` or `dsolve`.
    Wide,
}

/// A single 2D `STIX Two Math`-rendered button in the left collapsible visual keypad.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeypadKey {
    pub(crate) face: KeypadFace,
    /// Template inserted into `ExprInput` (auto-selecting the first `□` slot!).
    pub(crate) template: &'static str,
    pub(crate) caption_en: &'static str,
    pub(crate) caption_tr: &'static str,
    pub(crate) width: KeypadWidth,
}

impl KeypadKey {
    pub(crate) const fn caption(&self, lang: LangDto) -> &'static str {
        match lang {
            LangDto::En => self.caption_en,
            LangDto::Tr => self.caption_tr,
        }
    }
}

const fn k_num(sym: &'static str, template: &'static str) -> KeypadKey {
    KeypadKey {
        face: KeypadFace::Symbol(sym),
        template,
        caption_en: "",
        caption_tr: "",
        width: KeypadWidth::Compact,
    }
}

const fn k_sym(
    sym: &'static str,
    template: &'static str,
    caption_en: &'static str,
    caption_tr: &'static str,
) -> KeypadKey {
    KeypadKey {
        face: KeypadFace::Symbol(sym),
        template,
        caption_en,
        caption_tr,
        width: KeypadWidth::Standard,
    }
}

const fn k_math(
    display_code: &'static str,
    template: &'static str,
    caption_en: &'static str,
    caption_tr: &'static str,
) -> KeypadKey {
    KeypadKey {
        face: KeypadFace::Math2D(display_code),
        template,
        caption_en,
        caption_tr,
        width: KeypadWidth::Standard,
    }
}

const fn k_wide(
    display_code: &'static str,
    template: &'static str,
    caption_en: &'static str,
    caption_tr: &'static str,
) -> KeypadKey {
    KeypadKey {
        face: KeypadFace::Math2D(display_code),
        template,
        caption_en,
        caption_tr,
        width: KeypadWidth::Wide,
    }
}

const BASIC_KEYS: &[KeypadKey] = &[
    // Classic 4×4 calculator numpad + arithmetic operators
    k_num("7", "7"),
    k_num("8", "8"),
    k_num("9", "9"),
    k_num("÷", "/"),
    k_num("4", "4"),
    k_num("5", "5"),
    k_num("6", "6"),
    k_num("×", "*"),
    k_num("1", "1"),
    k_num("2", "2"),
    k_num("3", "3"),
    k_num("−", "-"),
    k_num("0", "0"),
    k_num(".", "."),
    k_num("=", " = "),
    k_num("+", "+"),
    // Core 2D math templates, powers, roots, constants & relations (3-col)
    k_math("(□)", "(□)", "Parens", "Parantez"),
    k_math("(□)/(□)", "(□)/(□)", "Fraction", "Kesir"),
    k_math("x^2", "^2", "Square", "Kare"),
    k_math("x^□", "□^□", "Power", "Üs"),
    k_math("sqrt(□)", "sqrt(□)", "Sqrt", "Karekök"),
    k_math("cbrt(□)", "cbrt(□)", "Cube root", "Küpkök"),
    k_math("nthroot(□, □)", "nthroot(□, □)", "n-th root", "n. Kök"),
    k_math("abs(□)", "abs(□)", "Abs", "Mutlak"),
    k_math("pi", "pi", "Pi", "Pi"),
    k_math("e", "e", "Euler e", "Euler e"),
    k_math("i", "i", "Imag i", "Sanal i"),
    k_math("inf", "inf", "Infinity", "Sonsuz"),
    k_math("□°", "°", "Degree", "Derece"),
    k_math("□!", "□!", "Factorial", "Faktöriyel"),
    k_sym("≤", " <= ", "Less/Eq", "Küçük/Eş"),
    k_sym("≥", " >= ", "Greater/Eq", "Büyük/Eş"),
    k_sym("≠", " != ", "Not Eq", "Eşit Değil"),
];

const TRIG_KEYS: &[KeypadKey] = &[
    k_math("sin(□)", "sin(□)", "Sine", "Sinüs"),
    k_math("cos(□)", "cos(□)", "Cosine", "Kosinüs"),
    k_math("tan(□)", "tan(□)", "Tangent", "Tanjant"),
    k_math("cot(□)", "cot(□)", "Cotangent", "Kotanjant"),
    k_math("sec(□)", "sec(□)", "Secant", "Sekant"),
    k_math("csc(□)", "csc(□)", "Cosecant", "Kosekant"),
    k_math("arcsin(□)", "arcsin(□)", "Arcsin", "Arksin"),
    k_math("arccos(□)", "arccos(□)", "Arccos", "Arkkos"),
    k_math("arctan(□)", "arctan(□)", "Arctan", "Arktan"),
    k_math("sinh(□)", "sinh(□)", "Sinh", "Sinh"),
    k_math("cosh(□)", "cosh(□)", "Cosh", "Cosh"),
    k_math("tanh(□)", "tanh(□)", "Tanh", "Tanh"),
    k_math("theta", "theta", "Theta", "Teta"),
    k_math("pi/2", "pi/2", "90° rad", "90° rad"),
    k_math("□°", "°", "Degrees", "Derece"),
];

const CALCULUS_KEYS: &[KeypadKey] = &[
    k_math("(d)/(dx)", "diff(□, x)", "d/dx", "1. Türev"),
    k_math("(d^2)/(dx^2)", "diff(□, x, 2)", "d²/dx²", "2. Türev"),
    k_math("integrate(□, x)", "integrate(□, x)", "Integral", "İntegral"),
    k_wide(
        "integrate(□, x, □, □)",
        "integrate(□, x, □, □)",
        "Definite Integral",
        "Belirli İntegral",
    ),
    k_wide("limit(□, x, □)", "limit(□, x, □)", "Limit", "Limit"),
    k_wide(
        "limit(□, x, □, plus)",
        "limit(□, x, □, plus)",
        "Right Limit (+)",
        "Sağdan Limit",
    ),
    k_wide(
        "limit(□, x, □, minus)",
        "limit(□, x, □, minus)",
        "Left Limit (−)",
        "Soldan Limit",
    ),
    k_sym("y′", "y'", "1st ODE y'", "1. Türev y'"),
    k_sym("y″", "y''", "2nd ODE y''", "2. Türev y''"),
    k_math("dsolve(□)", "dsolve(□, y, x)", "ODE Solve", "ODE Çöz"),
    k_wide(
        "rk45(f, x, y)",
        "rk45(□, x, y, 0, □, □)",
        "RK45 Numeric ODE",
        "RK45 Sayısal ODE",
    ),
    k_wide(
        "residue(f, z)",
        "residue(□, z, □)",
        "Complex Residue",
        "Kompleks Kalıntı",
    ),
];

const MATRIX_KEYS: &[KeypadKey] = &[
    // Ready matrix & vector dimension templates
    k_math(
        "[[□, □], [□, □]]",
        "[[□, □], [□, □]]",
        "2×2 Matrix",
        "2×2 Matris",
    ),
    k_sym(
        "[3×3]",
        "[[□, □, □], [□, □, □], [□, □, □]]",
        "3×3 Matrix",
        "3×3 Matris",
    ),
    k_sym(
        "[4×4]",
        "[[□, □, □, □], [□, □, □, □], [□, □, □, □], [□, □, □, □]]",
        "4×4 Matrix",
        "4×4 Matris",
    ),
    k_sym(
        "[2×3]",
        "[[□, □, □], [□, □, □]]",
        "2×3 Matrix",
        "2×3 Matris",
    ),
    k_sym(
        "[3×2]",
        "[[□, □], [□, □], [□, □]]",
        "3×2 Matrix",
        "3×2 Matris",
    ),
    k_math("[□, □, □]", "[□, □, □]", "1×3 Vector", "1×3 Vektör"),
    // Matrix & linear algebra operations
    k_math("det(A)", "det(□)", "Determinant", "Determinant"),
    k_math("A^(-1)", "inv(□)", "Inverse", "Ters Matris"),
    k_math("A^T", "transpose(□)", "Transpose", "Transpoz"),
    k_math("rref(A)", "rref(□)", "RREF", "RREF"),
    k_math("rank(A)", "rank(□)", "Rank", "Rank"),
    k_math("tr(A)", "trace(□)", "Trace", "İz (Trace)"),
    k_math("eig(A)", "eig(□)", "Eigenvalues", "Özdeğerler"),
    k_math("lu(A)", "lu(□)", "LU Decomp", "LU Ayrışım"),
    k_math("qr(A)", "qr(□)", "QR Decomp", "QR Ayrışım"),
    k_math("svd(A)", "svd(□)", "SVD", "SVD"),
    k_math("dot(u, v)", "dot(□, □)", "Dot Prod", "İç Çarpım"),
    k_math("cross(u, v)", "cross(□, □)", "Cross Prod", "Vektör Çarp."),
    k_sym("‖v‖", "norm(□)", "Vector Norm", "Vektör Normu"),
];

const NT_STAT_KEYS: &[KeypadKey] = &[
    k_math("C(n, k)", "comb(□, □)", "Comb", "Kombinasyon"),
    k_math("P(n, k)", "perm(□, □)", "Perm", "Permütasyon"),
    k_math("isprime(n)", "isprime(□)", "Prime?", "Asal mı?"),
    k_math("factor(n)", "factor(□)", "Factor", "Çarpanlar"),
    k_math("gcd(a, b)", "gcd(□, □)", "GCD", "EBOB"),
    k_math("lcm(a, b)", "lcm(□, □)", "LCM", "EKOK"),
    k_math("modpow(a, e)", "modpow(□, □, □)", "Mod Pow", "Mod Üs"),
    k_math("modinv(a, m)", "modinv(□, □)", "Mod Inv", "Mod Ters"),
    k_math("phi(n)", "totient(□)", "Euler φ(n)", "Euler φ(n)"),
    k_math("crt(r, m)", "crt(□, □, □, □)", "CRT", "Çin Kalan"),
    k_math("mean(x)", "mean([□, □])", "Mean", "Ortalama"),
    k_math("stddev(x)", "stddev([□, □])", "Std Dev", "Std Sapma"),
    k_wide(
        "linreg(x, y)",
        "linreg([□, □], [□, □])",
        "Linear Regression",
        "Doğrusal Regresyon",
    ),
    k_wide("normal_cdf(z)", "normal_cdf(□)", "Normal CDF", "Normal CDF"),
    k_wide(
        "markov(P)",
        "markov_stationary([[□, □], [□, □]])",
        "Markov Stationary",
        "Markov Durağan",
    ),
];

const LOGIC_SET_KEYS: &[KeypadKey] = &[
    k_sym("∧", " & ", "AND (&)", "VE (&)"),
    k_sym("∨", " | ", "OR (|)", "VEYA (|)"),
    k_sym("¬", "!", "NOT (!)", "DEĞİL (!)"),
    k_sym("→", " -> ", "Implies", "İse (->)"),
    k_sym("↔", " <-> ", "Iff", "Ancak (<->)"),
    k_math("tautology(p)", "tautology(\"□\")", "Tautology", "Totoloji"),
    k_math("sat(p)", "sat(\"□\")", "SAT Solver", "SAT Çözücü"),
    k_wide(
        "measure(S)",
        "lebesgue_measure(\"□\")",
        "Lebesgue Measure",
        "Lebesgue Ölçüsü",
    ),
    k_math(
        "cantor",
        "lebesgue_measure(\"cantor\")",
        "Cantor Set",
        "Cantor Kümesi",
    ),
    k_wide(
        "fat_cantor",
        "lebesgue_measure(\"fat_cantor(1/3)\")",
        "Fat Cantor (1/3)",
        "Kalın Cantor",
    ),
    k_math("alpha", "alpha", "Alpha", "Alfa"),
    k_math("beta", "beta", "Beta", "Beta"),
    k_math("gamma", "gamma", "Gamma", "Gama"),
    k_math("lambda", "lambda", "Lambda", "Lambda"),
    k_math("mu", "mu", "Mu", "Mü"),
    k_math("sigma", "sigma", "Sigma", "Sigma"),
    k_math("omega", "omega", "Omega", "Omega"),
    k_math("Delta", "Delta", "Delta Δ", "Delta Δ"),
    k_math("epsilon", "epsilon", "Epsilon", "Epsilon"),
    k_math("delta", "delta", "Delta δ", "Delta δ"),
];

#[cfg(test)]
mod tests {
    use mathrix_editor::MathViewCache;
    use mathrix_mathlayout::ColorRole;
    use mathrix_syntax::ParseConfig;

    use super::*;

    #[test]
    fn turkish_and_english_reference_queries_hit_expected_entries() {
        let cases = [
            ("kombinasyon", "comb"),
            ("combination", "comb"),
            ("permütasyon", "perm"),
            ("permutasyon", "perm"),
            ("faktöriyel", "factorial"),
            ("türev", "derivative"),
            ("karekök", "sqrt"),
            ("kutupsal", "polar"),
            ("denklem", "solve"),
            ("logaritma", "log"),
            ("limit", "limit"),
            ("asal", "isprime"),
            ("çarpan", "factor"),
            ("ebob", "gcd"),
            ("modüler", "modpow"),
            ("totient", "totient"),
            ("çin kalan", "crt"),
            ("integral", "integral"),
            ("belirli integral", "definite_integral"),
            ("matris", "matrix"),
            ("determinant", "det"),
            ("ters", "inv"),
            ("rref", "rref"),
            ("özdeğer", "eig"),
            ("birim", "convert"),
        ];
        for (query, expected_id) in cases {
            let hits = search_math_reference(query);
            assert!(
                hits.iter().any(|e| e.id == expected_id),
                "query `{query}` should match reference `{expected_id}`, got {:?}",
                hits.iter().map(|e| e.id).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn all_reference_formulas_and_keypad_keycaps_render_valid_2d_math_boxes() {
        let mut cache = MathViewCache::new();
        let cfg = ParseConfig::default();

        for entry in MATH_REFERENCE {
            let fbox = cache
                .layout_code(entry.formula_code, &cfg, 22.0, ColorRole::Exact)
                .unwrap_or_else(|| {
                    panic!(
                        "reference `{}` formula `{}` failed 2D layout",
                        entry.id, entry.formula_code
                    )
                });
            assert!(
                fbox.is_geometrically_valid(),
                "invalid formula MathBox for `{}`",
                entry.id
            );

            let tbox = cache
                .layout_code(entry.template, &cfg, 18.0, ColorRole::Ink)
                .unwrap_or_else(|| {
                    panic!(
                        "reference `{}` template `{}` failed 2D layout",
                        entry.id, entry.template
                    )
                });
            assert!(
                tbox.is_geometrically_valid(),
                "invalid template MathBox for `{}`",
                entry.id
            );
        }

        assert_eq!(KeypadTab::ALL.len(), 6);
        for entry in MATH_REFERENCE {
            assert!(!entry.params_guide(LangDto::En).is_empty());
            assert!(!entry.params_guide(LangDto::Tr).is_empty());
            assert!(RefCategory::REFERENCE_GROUPS.contains(&entry.category()));
        }
        let topo = MATH_REFERENCE
            .iter()
            .find(|e| e.id == "topology_check")
            .expect("topology_check ref exists");
        assert!(topo.params_guide(LangDto::En).contains("|X|"));
        assert!(topo.params_guide(LangDto::Tr).contains("|X|"));
        assert_eq!(
            topo.interactive_target(),
            Some(InteractiveTarget::Proof(ProofsTab::Topology))
        );
        assert!(search_math_reference_by_category("", RefCategory::Commands).is_empty());
        assert!(!search_math_reference_by_category("", RefCategory::Proofs).is_empty());
        for tab in KeypadTab::ALL {
            assert!(!tab.keys().is_empty());
            for key in tab.keys() {
                assert!(!key.template.is_empty());
                if let KeypadFace::Math2D(display_code) = key.face {
                    let kbox = cache
                        .layout_code(display_code, &cfg, 17.0, ColorRole::Ink)
                        .unwrap_or_else(|| {
                            panic!(
                                "keypad key `{}` (display `{display_code}`) failed 2D layout",
                                key.caption_en
                            )
                        });
                    assert!(
                        kbox.is_geometrically_valid(),
                        "invalid keycap MathBox for `{}`",
                        key.caption_en
                    );
                }
            }
        }
    }
}
