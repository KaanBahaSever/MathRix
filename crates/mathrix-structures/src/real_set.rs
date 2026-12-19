//! 1D Tarski `RealSet` algebra, exact Lebesgue measure (`m(C_α) = 1 - α`), and exact
//! topological/Borel/Baire classification with zero false positives.

use std::cmp::Ordering;
use std::fmt;

use mathrix_num::Rational;

use crate::StructureError;

/// Extended real line endpoint (`-∞`, exact rational `q`, or `+∞`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    NegInf,
    Finite(Rational),
    PosInf,
}

impl Ord for Endpoint {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::NegInf, Self::NegInf) | (Self::PosInf, Self::PosInf) => Ordering::Equal,
            (Self::NegInf, _) | (_, Self::PosInf) => Ordering::Less,
            (_, Self::NegInf) | (Self::PosInf, _) => Ordering::Greater,
            (Self::Finite(a), Self::Finite(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for Endpoint {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NegInf => write!(f, "-inf"),
            Self::Finite(r) => write!(f, "{r}"),
            Self::PosInf => write!(f, "inf"),
        }
    }
}

/// Non-empty 1D real interval (including singletons `[a, a]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interval {
    pub lo: Endpoint,
    pub lo_closed: bool,
    pub hi: Endpoint,
    pub hi_closed: bool,
}

impl Interval {
    /// Creates a normalized non-empty interval, returning `None` if empty.
    pub fn new(lo: Endpoint, lo_closed: bool, hi: Endpoint, hi_closed: bool) -> Option<Self> {
        let lo_c = if matches!(lo, Endpoint::NegInf) {
            false
        } else {
            lo_closed
        };
        let hi_c = if matches!(hi, Endpoint::PosInf) {
            false
        } else {
            hi_closed
        };
        match lo.cmp(&hi) {
            Ordering::Greater => None,
            Ordering::Equal => {
                if lo_c && hi_c && matches!(lo, Endpoint::Finite(_)) {
                    Some(Self {
                        lo,
                        lo_closed: true,
                        hi,
                        hi_closed: true,
                    })
                } else {
                    None
                }
            }
            Ordering::Less => Some(Self {
                lo,
                lo_closed: lo_c,
                hi,
                hi_closed: hi_c,
            }),
        }
    }

    pub fn is_singleton(&self) -> bool {
        self.lo == self.hi && self.lo_closed && self.hi_closed
    }

    /// Exact Lebesgue measure of this single interval.
    pub fn measure(&self) -> MeasureValue {
        match (&self.lo, &self.hi) {
            (Endpoint::Finite(a), Endpoint::Finite(b)) => {
                MeasureValue::Finite(b.clone() - a.clone())
            }
            _ => MeasureValue::Infinite,
        }
    }

    fn overlaps_or_touches(&self, other: &Self) -> bool {
        // Assumes `self.lo <= other.lo`.
        match self.hi.cmp(&other.lo) {
            Ordering::Greater => true,
            Ordering::Equal => self.hi_closed || other.lo_closed,
            Ordering::Less => false,
        }
    }

    fn merge_with(&self, other: &Self) -> Self {
        let (lo, lo_closed) = match self.lo.cmp(&other.lo) {
            Ordering::Less => (self.lo.clone(), self.lo_closed),
            Ordering::Greater => (other.lo.clone(), other.lo_closed),
            Ordering::Equal => (self.lo.clone(), self.lo_closed || other.lo_closed),
        };
        let (hi, hi_closed) = match self.hi.cmp(&other.hi) {
            Ordering::Greater => (self.hi.clone(), self.hi_closed),
            Ordering::Less => (other.hi.clone(), other.hi_closed),
            Ordering::Equal => (self.hi.clone(), self.hi_closed || other.hi_closed),
        };
        Self {
            lo,
            lo_closed,
            hi,
            hi_closed,
        }
    }

    fn intersect_one(&self, other: &Self) -> Option<Self> {
        let (lo, lo_closed) = match self.lo.cmp(&other.lo) {
            Ordering::Greater => (self.lo.clone(), self.lo_closed),
            Ordering::Less => (other.lo.clone(), other.lo_closed),
            Ordering::Equal => (self.lo.clone(), self.lo_closed && other.lo_closed),
        };
        let (hi, hi_closed) = match self.hi.cmp(&other.hi) {
            Ordering::Less => (self.hi.clone(), self.hi_closed),
            Ordering::Greater => (other.hi.clone(), other.hi_closed),
            Ordering::Equal => (self.hi.clone(), self.hi_closed && other.hi_closed),
        };
        Self::new(lo, lo_closed, hi, hi_closed)
    }
}

/// Exact Lebesgue measure value (`Rational` or `+∞`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeasureValue {
    Finite(Rational),
    Infinite,
}

impl fmt::Display for MeasureValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Finite(r) => write!(f, "{r}"),
            Self::Infinite => write!(f, "inf"),
        }
    }
}

/// Canonical 1D real set representation supporting finite unions of intervals/points and standard
/// Real Analysis showcase sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RealSet {
    /// Canonical sorted, disjoint, non-touching finite union of intervals (empty vec = `∅`).
    Intervals(Vec<Interval>),
    /// `{1/n : n ∈ ℕ, n >= 1}` (bounded, NOT closed since `0` is a limit point, nowhere dense).
    Harmonic,
    /// `ℚ` (dense, countable, `F_σ`, NOT `G_δ` by Baire Category Theorem, measure `0`).
    Rationals,
    /// `ℝ \ ℚ` (dense, `G_δ`, NOT `F_σ`, measure `∞`).
    Irrationals,
    /// `ℤ` (closed, unbounded, nowhere dense, measure `0`).
    Integers,
    /// Standard middle-thirds Cantor set `C ⊂ [0, 1]` (compact, nowhere dense, `m(C) = 0`).
    Cantor,
    /// Smith–Volterra–Cantor fat Cantor set `C_α ⊂ [0, 1]` (`0 < α < 1`, exact `m(C_α) = 1 - α`).
    FatCantor(Rational),
    /// Disjoint union of a bounded `[0, 1]` special set (`Cantor`, `FatCantor`, `Harmonic`)
    /// with intervals lying strictly outside `[0, 1]`.
    DisjointSpecialUnion {
        special: Box<RealSet>,
        intervals: Vec<Interval>,
    },
}

impl RealSet {
    pub fn empty() -> Self {
        Self::Intervals(Vec::new())
    }

    pub fn all_reals() -> Self {
        Self::Intervals(vec![Interval {
            lo: Endpoint::NegInf,
            lo_closed: false,
            hi: Endpoint::PosInf,
            hi_closed: false,
        }])
    }

    pub fn from_intervals(mut raw: Vec<Interval>) -> Self {
        raw.sort_by(|a, b| {
            a.lo.cmp(&b.lo)
                .then_with(|| b.lo_closed.cmp(&a.lo_closed))
                .then_with(|| a.hi.cmp(&b.hi))
        });
        let mut merged: Vec<Interval> = Vec::with_capacity(raw.len());
        for iv in raw {
            if let Some(last) = merged.last_mut()
                && last.overlaps_or_touches(&iv)
            {
                *last = last.merge_with(&iv);
            } else {
                merged.push(iv);
            }
        }
        Self::Intervals(merged)
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Intervals(v) if v.is_empty())
    }

    pub fn is_all_reals(&self) -> bool {
        matches!(
            self,
            Self::Intervals(v)
                if v.len() == 1
                    && v[0].lo == Endpoint::NegInf
                    && v[0].hi == Endpoint::PosInf
        )
    }

    /// Set union `A ∪ B`.
    pub fn union(&self, other: &Self) -> Result<Self, StructureError> {
        if self.is_empty() {
            return Ok(other.clone());
        }
        if other.is_empty() {
            return Ok(self.clone());
        }
        if self.is_all_reals() || other.is_all_reals() {
            return Ok(Self::all_reals());
        }
        match (self, other) {
            (Self::Intervals(a), Self::Intervals(b)) => {
                let mut all = Vec::with_capacity(a.len() + b.len());
                all.extend(a.iter().cloned());
                all.extend(b.iter().cloned());
                Ok(Self::from_intervals(all))
            }
            (Self::Rationals, Self::Irrationals) | (Self::Irrationals, Self::Rationals) => {
                Ok(Self::all_reals())
            }
            (
                sp @ (Self::Cantor | Self::FatCantor(_) | Self::Harmonic),
                Self::Intervals(ivs),
            )
            | (
                Self::Intervals(ivs),
                sp @ (Self::Cantor | Self::FatCantor(_) | Self::Harmonic),
            ) if intervals_disjoint_from_unit(ivs) => Ok(Self::DisjointSpecialUnion {
                special: Box::new(sp.clone()),
                intervals: ivs.clone(),
            }),
            (
                Self::DisjointSpecialUnion { special, intervals },
                Self::Intervals(extra),
            )
            | (
                Self::Intervals(extra),
                Self::DisjointSpecialUnion { special, intervals },
            ) if intervals_disjoint_from_unit(extra) => {
                let mut all = intervals.clone();
                all.extend(extra.iter().cloned());
                let Self::Intervals(merged) = Self::from_intervals(all) else {
                    unreachable!();
                };
                Ok(Self::DisjointSpecialUnion {
                    special: special.clone(),
                    intervals: merged,
                })
            }
            (a, b) if a == b => Ok(a.clone()),
            _ => Err(StructureError::UnsupportedSetOp(
                "exact union between incompatible non-interval canonical sets is not represented in 1D Tarski normal form".to_owned(),
            )),
        }
    }

    /// Set intersection `A ∩ B`.
    pub fn intersect(&self, other: &Self) -> Result<Self, StructureError> {
        if self.is_empty() || other.is_empty() {
            return Ok(Self::empty());
        }
        if self.is_all_reals() {
            return Ok(other.clone());
        }
        if other.is_all_reals() {
            return Ok(self.clone());
        }
        match (self, other) {
            (Self::Intervals(a), Self::Intervals(b)) => {
                let mut out = Vec::new();
                for ia in a {
                    for ib in b {
                        if let Some(inter) = ia.intersect_one(ib) {
                            out.push(inter);
                        }
                    }
                }
                Ok(Self::from_intervals(out))
            }
            (Self::Rationals, Self::Irrationals) | (Self::Irrationals, Self::Rationals) => {
                Ok(Self::empty())
            }
            (a, b) if a == b => Ok(a.clone()),
            _ => Err(StructureError::UnsupportedSetOp(
                "exact intersection between incompatible non-interval canonical sets is not represented".to_owned(),
            )),
        }
    }

    /// Set complement `ℝ \ A`.
    pub fn complement(&self) -> Result<Self, StructureError> {
        match self {
            Self::Intervals(v) => {
                if v.is_empty() {
                    return Ok(Self::all_reals());
                }
                let mut out = Vec::new();
                let mut cursor = Endpoint::NegInf;
                let mut cursor_closed = false;
                for iv in v {
                    if let Some(gap) =
                        Interval::new(cursor, cursor_closed, iv.lo.clone(), !iv.lo_closed)
                    {
                        out.push(gap);
                    }
                    cursor = iv.hi.clone();
                    cursor_closed = !iv.hi_closed;
                }
                if let Some(tail) = Interval::new(cursor, cursor_closed, Endpoint::PosInf, false) {
                    out.push(tail);
                }
                Ok(Self::from_intervals(out))
            }
            Self::Rationals => Ok(Self::Irrationals),
            Self::Irrationals => Ok(Self::Rationals),
            _ => Err(StructureError::UnsupportedSetOp(
                "complement of this canonical special set is not represented as a finite interval union".to_owned(),
            )),
        }
    }
}

/// Complete exact topological & descriptive-set-theoretic classification of a 1D [`RealSet`].
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetClassification {
    pub open: bool,
    pub closed: bool,
    pub clopen: bool,
    pub bounded: bool,
    pub compact: bool,
    pub connected: bool,
    pub dense: bool,
    pub nowhere_dense: bool,
    pub borel: bool,
    pub f_sigma: bool,
    pub g_delta: bool,
    pub measure: MeasureValue,
    pub summary: String,
}

/// Computes the exact 1D Lebesgue measure `m(A)`.
pub fn lebesgue_measure(set: &RealSet) -> MeasureValue {
    match set {
        RealSet::Intervals(ivs) => {
            let mut total = Rational::zero();
            for iv in ivs {
                match iv.measure() {
                    MeasureValue::Infinite => return MeasureValue::Infinite,
                    MeasureValue::Finite(len) => total = total + len,
                }
            }
            MeasureValue::Finite(total)
        }
        RealSet::Harmonic | RealSet::Rationals | RealSet::Integers | RealSet::Cantor => {
            MeasureValue::Finite(Rational::zero())
        }
        RealSet::Irrationals => MeasureValue::Infinite,
        RealSet::FatCantor(alpha) => MeasureValue::Finite(Rational::one() - alpha.clone()),
        RealSet::DisjointSpecialUnion { special, intervals } => {
            let m1 = lebesgue_measure(special);
            let m2 = lebesgue_measure(&RealSet::Intervals(intervals.clone()));
            match (m1, m2) {
                (MeasureValue::Finite(a), MeasureValue::Finite(b)) => MeasureValue::Finite(a + b),
                _ => MeasureValue::Infinite,
            }
        }
    }
}

/// Classifies a 1D [`RealSet`] across all standard topological, Borel, and Baire properties.
pub fn set_classify(set: &RealSet) -> SetClassification {
    let measure = lebesgue_measure(set);
    match set {
        RealSet::Harmonic => SetClassification {
            open: false,
            closed: false,
            clopen: false,
            bounded: true,
            compact: false,
            connected: false,
            dense: false,
            nowhere_dense: true,
            borel: true,
            f_sigma: true,
            g_delta: true,
            measure,
            summary: "{1/n}: bounded, nowhere_dense, borel, f_sigma, g_delta, m=0; NOT closed (0 is a limit point not in set), NOT compact".to_owned(),
        },
        RealSet::Rationals => SetClassification {
            open: false,
            closed: false,
            clopen: false,
            bounded: false,
            compact: false,
            connected: false,
            dense: true,
            nowhere_dense: false,
            borel: true,
            f_sigma: true,
            g_delta: false,
            measure,
            summary: "Q: dense, borel, f_sigma, m=0; NOT open, NOT closed, NOT g_delta (Baire Category Theorem)".to_owned(),
        },
        RealSet::Irrationals => SetClassification {
            open: false,
            closed: false,
            clopen: false,
            bounded: false,
            compact: false,
            connected: false,
            dense: true,
            nowhere_dense: false,
            borel: true,
            f_sigma: false,
            g_delta: true,
            measure,
            summary: "R\\Q: dense, borel, g_delta, m=inf; NOT open, NOT closed, NOT f_sigma (Baire Category Theorem)".to_owned(),
        },
        RealSet::Integers => SetClassification {
            open: false,
            closed: true,
            clopen: false,
            bounded: false,
            compact: false,
            connected: false,
            dense: false,
            nowhere_dense: true,
            borel: true,
            f_sigma: true,
            g_delta: true,
            measure,
            summary: "Z: closed, nowhere_dense, borel, f_sigma, g_delta, m=0; unbounded, NOT compact".to_owned(),
        },
        RealSet::Cantor => SetClassification {
            open: false,
            closed: true,
            clopen: false,
            bounded: true,
            compact: true,
            connected: false,
            dense: false,
            nowhere_dense: true,
            borel: true,
            f_sigma: true,
            g_delta: true,
            measure,
            summary: "Cantor: closed, bounded, compact, nowhere_dense, borel, f_sigma, g_delta, m=0; NOT connected".to_owned(),
        },
        RealSet::FatCantor(alpha) => SetClassification {
            open: false,
            closed: true,
            clopen: false,
            bounded: true,
            compact: true,
            connected: false,
            dense: false,
            nowhere_dense: true,
            borel: true,
            f_sigma: true,
            g_delta: true,
            measure: measure.clone(),
            summary: format!("FatCantor({alpha}): closed, bounded, compact, nowhere_dense, borel, f_sigma, g_delta, m={measure}; NOT connected"),
        },
        RealSet::DisjointSpecialUnion { special, intervals } => {
            let cs = set_classify(special);
            let ci = set_classify(&RealSet::Intervals(intervals.clone()));
            let closed = cs.closed && ci.closed;
            let bounded = cs.bounded && ci.bounded;
            let compact = closed && bounded;
            let nowhere_dense = cs.nowhere_dense && ci.nowhere_dense;
            SetClassification {
                open: false,
                closed,
                clopen: false,
                bounded,
                compact,
                connected: false,
                dense: false,
                nowhere_dense,
                borel: true,
                f_sigma: cs.f_sigma && ci.f_sigma,
                g_delta: cs.g_delta && ci.g_delta,
                measure: measure.clone(),
                summary: format!(
                    "disjoint union (closed={closed}, bounded={bounded}, compact={compact}, m={measure})"
                ),
            }
        }
        RealSet::Intervals(ivs) => {
            if ivs.is_empty() {
                return SetClassification {
                    open: true,
                    closed: true,
                    clopen: true,
                    bounded: true,
                    compact: true,
                    connected: true,
                    dense: false,
                    nowhere_dense: true,
                    borel: true,
                    f_sigma: true,
                    g_delta: true,
                    measure,
                    summary: "empty: clopen, bounded, compact, connected, nowhere_dense, borel, m=0".to_owned(),
                };
            }
            if set.is_all_reals() {
                return SetClassification {
                    open: true,
                    closed: true,
                    clopen: true,
                    bounded: false,
                    compact: false,
                    connected: true,
                    dense: true,
                    nowhere_dense: false,
                    borel: true,
                    f_sigma: true,
                    g_delta: true,
                    measure,
                    summary: "R: clopen, connected, dense, borel, f_sigma, g_delta, m=inf; unbounded, NOT compact".to_owned(),
                };
            }

            let open = ivs.iter().all(|iv| {
                (!matches!(iv.lo, Endpoint::Finite(_)) || !iv.lo_closed)
                    && (!matches!(iv.hi, Endpoint::Finite(_)) || !iv.hi_closed)
            });
            let closed = ivs.iter().all(|iv| {
                (!matches!(iv.lo, Endpoint::Finite(_)) || iv.lo_closed)
                    && (!matches!(iv.hi, Endpoint::Finite(_)) || iv.hi_closed)
            });
            let clopen = open && closed;
            let bounded = matches!(ivs.first().map(|i| &i.lo), Some(Endpoint::Finite(_)))
                && matches!(ivs.last().map(|i| &i.hi), Some(Endpoint::Finite(_)));
            let compact = closed && bounded;
            let connected = ivs.len() == 1;
            // Dense in `R` iff closure equals `R`: spans `-inf` to `+inf` with only isolated missing points.
            let dense = ivs.first().is_some_and(|i| i.lo == Endpoint::NegInf)
                && ivs.last().is_some_and(|i| i.hi == Endpoint::PosInf)
                && ivs.windows(2).all(|w| w[0].hi == w[1].lo);
            let nowhere_dense = ivs.iter().all(Interval::is_singleton);

            let mut tags = Vec::new();
            if open {
                tags.push("open");
            }
            if closed {
                tags.push("closed");
            }
            if clopen {
                tags.push("clopen");
            }
            if bounded {
                tags.push("bounded");
            }
            if compact {
                tags.push("compact");
            }
            if connected {
                tags.push("connected");
            }
            if dense {
                tags.push("dense");
            }
            if nowhere_dense {
                tags.push("nowhere_dense");
            }
            tags.push("borel");
            tags.push("f_sigma");
            tags.push("g_delta");

            SetClassification {
                open,
                closed,
                clopen,
                bounded,
                compact,
                connected,
                dense,
                nowhere_dense,
                borel: true,
                f_sigma: true,
                g_delta: true,
                measure: measure.clone(),
                summary: format!("{}, m={measure}", tags.join(", ")),
            }
        }
    }
}

/// Parses a human-readable 1D [`RealSet`] expression.
pub fn parse_real_set(raw: &str) -> Result<RealSet, StructureError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(StructureError::InvalidSet(
            "empty set expression".to_owned(),
        ));
    }
    let low = s.to_ascii_lowercase();

    // Named canonical sets.
    match low.as_str() {
        "empty" | "∅" | "{}" => return Ok(RealSet::empty()),
        "r" | "ℝ" | "reals" | "real" => return Ok(RealSet::all_reals()),
        "q" | "ℚ" | "rationals" => return Ok(RealSet::Rationals),
        "r\\q" | "ℝ\\ℚ" | "r-q" | "irrationals" => return Ok(RealSet::Irrationals),
        "z" | "ℤ" | "integers" => return Ok(RealSet::Integers),
        "harmonic" | "{1/n}" => return Ok(RealSet::Harmonic),
        "cantor" => return Ok(RealSet::Cantor),
        _ => {}
    }

    // Infix union (` U ` or `∪`) and intersection (` ∩ ` / `∩`) MUST be checked BEFORE prefix
    // calls like `complement(...)` or `fat_cantor(...)` so `complement([0, 1]) U (2, 3)` and
    // `fat_cantor(1/3) U (2, 3)` parse cleanly!
    if let Some(parts) = split_infix_top_level(s, &[" U ", " ∪ ", "∪"]) {
        let mut acc = parse_real_set(parts[0])?;
        for p in &parts[1..] {
            acc = acc.union(&parse_real_set(p)?)?;
        }
        return Ok(acc);
    }
    if let Some(parts) = split_infix_top_level(s, &[" ∩ ", "∩"]) {
        let mut acc = parse_real_set(parts[0])?;
        for p in &parts[1..] {
            acc = acc.intersect(&parse_real_set(p)?)?;
        }
        return Ok(acc);
    }

    // Parametric fat Cantor set `fat_cantor(alpha)`.
    if let Some(inner) = strip_call(s, "fat_cantor") {
        let alpha = parse_rational_exact(inner)?;
        if alpha <= Rational::zero() || alpha >= Rational::one() {
            return Err(StructureError::InvalidSet(format!(
                "fat_cantor(alpha) requires 0 < alpha < 1, got {alpha}"
            )));
        }
        return Ok(RealSet::FatCantor(alpha));
    }

    // Compound functional operations: `union(A, B)`, `intersect(A, B)`, `complement(A)`.
    if let Some(inner) = strip_call(s, "union") {
        let parts = split_top_level(inner, ',')?;
        if parts.is_empty() {
            return Ok(RealSet::empty());
        }
        let mut acc = parse_real_set(parts[0])?;
        for part in &parts[1..] {
            acc = acc.union(&parse_real_set(part)?)?;
        }
        return Ok(acc);
    }
    if let Some(inner) = strip_call(s, "intersect") {
        let parts = split_top_level(inner, ',')?;
        if parts.is_empty() {
            return Ok(RealSet::all_reals());
        }
        let mut acc = parse_real_set(parts[0])?;
        for part in &parts[1..] {
            acc = acc.intersect(&parse_real_set(part)?)?;
        }
        return Ok(acc);
    }
    if let Some(inner) = strip_call(s, "complement") {
        return parse_real_set(inner)?.complement();
    }

    // Finite point set `{a, b, c}`.
    if s.starts_with('{') && s.ends_with('}') {
        let body = s[1..s.len() - 1].trim();
        if body.is_empty() {
            return Ok(RealSet::empty());
        }
        let mut ivs = Vec::new();
        for tok in body.split(',') {
            let q = parse_rational_exact(tok.trim())?;
            if let Some(iv) =
                Interval::new(Endpoint::Finite(q.clone()), true, Endpoint::Finite(q), true)
            {
                ivs.push(iv);
            }
        }
        return Ok(RealSet::from_intervals(ivs));
    }

    // Single interval `[a, b]`, `(a, b)`, `[a, b)`, `(a, b]`.
    let bytes = s.as_bytes();
    if bytes.len() >= 3
        && (bytes[0] == b'[' || bytes[0] == b'(')
        && (bytes[bytes.len() - 1] == b']' || bytes[bytes.len() - 1] == b')')
    {
        let lo_closed = bytes[0] == b'[';
        let hi_closed = bytes[bytes.len() - 1] == b']';
        let body = &s[1..s.len() - 1];
        let parts = split_top_level(body, ',')?;
        if parts.len() != 2 {
            return Err(StructureError::InvalidSet(format!(
                "interval `{s}` must have exactly two endpoints"
            )));
        }
        let lo = parse_endpoint(parts[0])?;
        let hi = parse_endpoint(parts[1])?;
        return match Interval::new(lo, lo_closed, hi, hi_closed) {
            Some(iv) => Ok(RealSet::Intervals(vec![iv])),
            None => Ok(RealSet::empty()),
        };
    }

    Err(StructureError::InvalidSet(format!(
        "unrecognized 1D real set expression `{s}`"
    )))
}

fn parse_endpoint(raw: &str) -> Result<Endpoint, StructureError> {
    let t = raw.trim().to_ascii_lowercase();
    match t.as_str() {
        "-inf" | "-∞" | "-infinity" => Ok(Endpoint::NegInf),
        "inf" | "+inf" | "∞" | "+∞" | "infinity" => Ok(Endpoint::PosInf),
        _ => Ok(Endpoint::Finite(parse_rational_exact(&t)?)),
    }
}

pub(crate) fn parse_rational_exact(raw: &str) -> Result<Rational, StructureError> {
    let t = raw.trim();
    if let Some((num_s, den_s)) = t.split_once('/') {
        let num = num_s.trim().parse::<i64>().map_err(|_| {
            StructureError::InvalidSet(format!("invalid rational numerator `{num_s}`"))
        })?;
        let den = den_s.trim().parse::<i64>().map_err(|_| {
            StructureError::InvalidSet(format!("invalid rational denominator `{den_s}`"))
        })?;
        return Rational::from_i64_pair(num, den).map_err(|_| {
            StructureError::InvalidSet("zero denominator in rational endpoint".to_owned())
        });
    }
    Rational::from_decimal_str(t)
        .map_err(|_| StructureError::InvalidSet(format!("invalid rational `{t}`")))
}

fn intervals_disjoint_from_unit(ivs: &[Interval]) -> bool {
    let zero = Endpoint::Finite(Rational::zero());
    let one = Endpoint::Finite(Rational::one());
    ivs.iter().all(|iv| {
        (iv.hi < zero || (iv.hi == zero && !iv.hi_closed))
            || (iv.lo > one || (iv.lo == one && !iv.lo_closed))
    })
}

fn strip_call<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let low = s.to_ascii_lowercase();
    if low.starts_with(name) && s.ends_with(')') {
        let rest = s[name.len()..].trim_start();
        if rest.starts_with('(') {
            // Verify that the opening `(` matches the VERY LAST `)` (never split `f(a) U (b)`!).
            let mut depth = 0i32;
            for (idx, ch) in rest.char_indices() {
                match ch {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => {
                        depth -= 1;
                        if depth == 0 && idx + ch.len_utf8() < rest.len() {
                            return None;
                        }
                    }
                    _ => {}
                }
            }
            if depth == 0 {
                return Some(&rest[1..rest.len() - 1]);
            }
        }
    }
    None
}

fn split_top_level(s: &str, sep: char) -> Result<Vec<&str>, StructureError> {
    let mut parts = Vec::new();
    // Unified grouping depth handles half-open intervals `[a, b)` and `(a, b]` cleanly!
    let mut group_depth = 0i32;
    let mut brace_depth = 0i32;
    let mut start = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' | '[' => group_depth += 1,
            ')' | ']' => {
                group_depth -= 1;
                if group_depth < 0 {
                    return Err(StructureError::InvalidSet(format!(
                        "unbalanced delimiters in `{s}`"
                    )));
                }
            }
            '{' => brace_depth += 1,
            '}' => {
                brace_depth -= 1;
                if brace_depth < 0 {
                    return Err(StructureError::InvalidSet(format!(
                        "unbalanced braces in `{s}`"
                    )));
                }
            }
            c if c == sep && group_depth == 0 && brace_depth == 0 => {
                parts.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    if group_depth != 0 || brace_depth != 0 {
        return Err(StructureError::InvalidSet(format!(
            "unbalanced delimiters in `{s}`"
        )));
    }
    parts.push(s[start..].trim());
    Ok(parts)
}

fn split_infix_top_level<'a>(s: &'a str, ops: &[&str]) -> Option<Vec<&'a str>> {
    let mut depth = 0i32;
    let mut splits = Vec::new();
    let mut i = 0usize;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        let ch = s[i..].chars().next()?;
        match ch {
            '(' | '[' | '{' => {
                depth += 1;
                i += ch.len_utf8();
                continue;
            }
            ')' | ']' | '}' => {
                depth -= 1;
                i += ch.len_utf8();
                continue;
            }
            _ => {}
        }
        if depth == 0 {
            let mut matched = None;
            for &op in ops {
                if s[i..].starts_with(op) {
                    matched = Some(op.len());
                    break;
                }
            }
            if let Some(op_len) = matched {
                splits.push((i, i + op_len));
                i += op_len;
                continue;
            }
        }
        i += ch.len_utf8();
    }
    if splits.is_empty() {
        return None;
    }
    let mut parts = Vec::with_capacity(splits.len() + 1);
    let mut prev = 0;
    for (a, b) in splits {
        parts.push(s[prev..a].trim());
        prev = b;
    }
    parts.push(s[prev..].trim());
    Some(parts)
}
