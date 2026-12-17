use std::cmp::Ordering;

use mathrix_num::{DecimalRepr, Integer, Rational};

use crate::arena::{Arena, BuiltinFn, Constant, ExprId, Func, Node, RelOp};
use crate::symbol::SymbolTable;

/// Sign of a term inside [`DNode::Sum`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Sign {
    /// Positive term (`+ t`).
    Plus,
    /// Negative term (`- t`).
    Minus,
}

/// Options controlling `CoreIR → DisplayIR` de-canonicalization.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DisplayOptions {
    /// Order polynomial sums in descending degree of the primary variable (default: `true`).
    pub descending_poly: bool,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            descending_poly: true,
        }
    }
}

/// Owned, human-oriented `DisplayIR` expression tree (ADR-0003).
///
/// Printers (`print_code`, `print_latex`, `print_unicode`) consume [`DNode`] without needing to
/// understand `CoreIR` internals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DNode {
    /// Exact integer.
    Int(Integer),
    /// Exact reduced rational (denominator > 1).
    Rat(Rational),
    /// Formatted decimal representation.
    Decimal(DecimalRepr),
    /// Symbolic variable name.
    Sym(String),
    /// Mathematical constant.
    Const(Constant),
    /// Unary negation `-x`.
    Neg(Box<DNode>),
    /// Sum with signed terms (`len >= 2`).
    Sum(Vec<(Sign, DNode)>),
    /// Product of positive factors (`len >= 2`).
    Product(Vec<DNode>),
    /// Fraction `num / den`.
    Frac(Box<DNode>, Box<DNode>),
    /// Radical `√radicand` (`index == None`) or `ⁿ√radicand`.
    Root {
        /// Optional integer root index (`None` for square root).
        index: Option<Box<DNode>>,
        /// Radicand expression.
        radicand: Box<DNode>,
    },
    /// Power `base ^ exp`.
    Pow(Box<DNode>, Box<DNode>),
    /// Explicit grouping `(inner)`.
    Paren(Box<DNode>),
    /// Function application `name(args...)`.
    Apply {
        /// Canonical function name.
        name: String,
        /// Arguments.
        args: Vec<DNode>,
    },
    /// Postfix factorial `x!`.
    Factorial(Box<DNode>),
    /// Binary relation `lhs op rhs`.
    Rel {
        /// Comparison operator.
        op: RelOp,
        /// Left-hand side.
        lhs: Box<DNode>,
        /// Right-hand side.
        rhs: Box<DNode>,
    },
    /// Dense row-major `rows × cols` matrix (1-row matrices represent vectors).
    Matrix {
        /// Number of rows (`>= 1`).
        rows: u16,
        /// Number of columns (`>= 1`).
        cols: u16,
        /// Row-major entries.
        entries: Vec<DNode>,
    },
    /// Quoted UTF-8 string literal (e.g. unit names `"m/s^2"`).
    Str(String),
    /// Error placeholder.
    Error(String),
}

/// Converts a `CoreIR` expression rooted at `id` into human-oriented [`DNode`].
///
/// De-canonicalizations performed (preserving exact mathematical value):
/// - `Pow(x, 1/2)` → `Root { index: None, radicand: x }`
/// - `Pow(x, 1/n)` (integer `n >= 3`) → `Root { index: Some(n), radicand: x }`
/// - `Pow(x, -1)` → `Frac(1, x)`
/// - `Pow(x, -k)` (positive integer or rational `k`) → `Frac(1, Pow(x, k))`
/// - `Mul` splits negative-exponent factors into denominator (`Frac`) and pulls out `-1` sign
/// - `Add` converts negative terms into `(Sign::Minus, abs_term)` and optionally orders
///   univariate polynomials in descending degree.
pub fn to_display(arena: &Arena, syms: &SymbolTable, id: ExprId, opts: &DisplayOptions) -> DNode {
    match arena.get(id) {
        Node::Integer(i) => {
            if i.is_negative() {
                DNode::Neg(Box::new(DNode::Int(i.abs())))
            } else {
                DNode::Int(i.clone())
            }
        }
        Node::Rational(r) => {
            if r.is_negative() {
                DNode::Neg(Box::new(DNode::Rat(r.abs())))
            } else {
                DNode::Rat(r.clone())
            }
        }
        Node::Symbol(s) => DNode::Sym(syms.name(*s).to_owned()),
        Node::Constant(c) => DNode::Const(*c),
        Node::Add(terms) => display_add(arena, syms, terms, *opts),
        Node::Mul(factors) => display_mul(arena, syms, factors, *opts),
        Node::Pow(base, exp) => display_pow(arena, syms, *base, *exp, *opts),
        Node::Apply(func, args) => {
            if *func == Func::Builtin(BuiltinFn::Factorial) && args.len() == 1 {
                return DNode::Factorial(Box::new(to_display(arena, syms, args[0], opts)));
            }
            let name = match func {
                Func::Builtin(bf) => bf.code_name().to_owned(),
                Func::User(s) => syms.name(*s).to_owned(),
            };
            let d_args = args
                .iter()
                .map(|&a| to_display(arena, syms, a, opts))
                .collect();
            DNode::Apply { name, args: d_args }
        }
        Node::Rel(op, lhs, rhs) => DNode::Rel {
            op: *op,
            lhs: Box::new(to_display(arena, syms, *lhs, opts)),
            rhs: Box::new(to_display(arena, syms, *rhs, opts)),
        },
        Node::Matrix {
            rows,
            cols,
            entries,
        } => DNode::Matrix {
            rows: *rows,
            cols: *cols,
            entries: entries
                .iter()
                .map(|&e| to_display(arena, syms, e, opts))
                .collect(),
        },
        Node::Str(s) => DNode::Str(s.to_string()),
    }
}

fn display_add(arena: &Arena, syms: &SymbolTable, terms: &[ExprId], opts: DisplayOptions) -> DNode {
    let mut ordered: Vec<ExprId> = terms.to_vec();
    if opts.descending_poly && is_polynomial_like(arena, &ordered) {
        // Order by descending degree of the dominant symbol; break ties with reverse Arena::cmp
        // for symbolic terms and put pure constants last.
        ordered.sort_by(|&a, &b| {
            let da = term_degree(arena, a);
            let db = term_degree(arena, b);
            db.cmp(&da).then_with(|| arena.cmp(syms, a, b))
        });
    }

    let mut signed_terms = Vec::with_capacity(ordered.len());
    for term in ordered {
        let (sign, abs_node) = display_signed_term(arena, syms, term, opts);
        signed_terms.push((sign, abs_node));
    }
    DNode::Sum(signed_terms)
}

/// Checks if a sum contains at least one symbolic polynomial term (`x`, `x^k`, `c * x^k`) so
/// descending-degree ordering makes expressions like `x^2 + 2*x + 1` natural while leaving
/// purely constant radical sums like `2 + 2*sqrt(2)` in canonical ascending order.
fn is_polynomial_like(arena: &Arena, terms: &[ExprId]) -> bool {
    terms.iter().any(|&t| term_degree(arena, t) > 0)
}

/// Extracts non-negative integer degree in symbolic variables for display ordering (`0` for
/// constants / radical constants).
fn term_degree(arena: &Arena, id: ExprId) -> i64 {
    match arena.get(id) {
        Node::Symbol(_) => 1,
        Node::Pow(base, exp) => {
            if matches!(arena.get(*base), Node::Symbol(_))
                && let Node::Integer(k) = arena.get(*exp)
                && let Some(kv) = k.to_i64()
                && kv > 0
            {
                return kv;
            }
            0
        }
        Node::Mul(factors) => {
            let mut deg = 0i64;
            for &f in factors {
                deg = deg.saturating_add(term_degree(arena, f));
            }
            deg
        }
        _ => 0,
    }
}

fn display_signed_term(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
    opts: DisplayOptions,
) -> (Sign, DNode) {
    match to_display(arena, syms, id, &opts) {
        DNode::Neg(inner) => (Sign::Minus, *inner),
        other => (Sign::Plus, other),
    }
}

fn display_mul(
    arena: &Arena,
    syms: &SymbolTable,
    factors: &[ExprId],
    opts: DisplayOptions,
) -> DNode {
    let mut negative = false;
    let mut num_factors: Vec<DNode> = Vec::new();
    let mut den_factors: Vec<DNode> = Vec::new();

    for &f in factors {
        match arena.get(f) {
            Node::Integer(i) if i.is_neg_one() => {
                negative = !negative;
            }
            Node::Integer(i) if i.is_negative() => {
                negative = !negative;
                num_factors.push(DNode::Int(i.abs()));
            }
            Node::Rational(r) => {
                if r.is_negative() {
                    negative = !negative;
                }
                let abs_r = r.abs();
                let n = abs_r.numer();
                let d = abs_r.denom();
                if !n.is_one() {
                    num_factors.push(DNode::Int(n));
                }
                if !d.is_one() {
                    den_factors.push(DNode::Int(d));
                }
            }
            Node::Pow(base, exp) => {
                if let Some(pos_exp) = positive_negation_of_exp(arena, *exp) {
                    match display_pow_positive_exp(arena, syms, *base, pos_exp, opts) {
                        DNode::Neg(inner) => {
                            negative = !negative;
                            if !matches!(inner.as_ref(), DNode::Int(i) if i.is_one()) {
                                den_factors.push(*inner);
                            }
                        }
                        other => den_factors.push(other),
                    }
                } else {
                    num_factors.push(display_pow(arena, syms, *base, *exp, opts));
                }
            }
            _ => match to_display(arena, syms, f, &opts) {
                DNode::Neg(inner) => {
                    negative = !negative;
                    num_factors.push(*inner);
                }
                other => num_factors.push(other),
            },
        }
    }

    let num = collapse_product(num_factors);
    let body = if den_factors.is_empty() {
        num
    } else {
        let den = collapse_product(den_factors);
        DNode::Frac(Box::new(num), Box::new(den))
    };

    if negative && !matches!(&body, DNode::Int(i) if i.is_zero()) {
        DNode::Neg(Box::new(body))
    } else {
        body
    }
}

fn collapse_product(mut factors: Vec<DNode>) -> DNode {
    match factors.len() {
        0 => DNode::Int(Integer::one()),
        1 => factors.pop().expect("len == 1"),
        _ => DNode::Product(factors),
    }
}

enum PosExp {
    One,
    Int(Integer),
    Rat(Rational),
}

fn positive_negation_of_exp(arena: &Arena, exp: ExprId) -> Option<PosExp> {
    match arena.get(exp) {
        Node::Integer(i) if i.is_neg_one() => Some(PosExp::One),
        Node::Integer(i) if i.is_negative() => Some(PosExp::Int(i.abs())),
        Node::Rational(r) if r.is_negative() => Some(PosExp::Rat(r.abs())),
        _ => None,
    }
}

fn display_pow_positive_exp(
    arena: &Arena,
    syms: &SymbolTable,
    base: ExprId,
    pos_exp: PosExp,
    opts: DisplayOptions,
) -> DNode {
    let db = to_display(arena, syms, base, &opts);
    match pos_exp {
        PosExp::One => db,
        PosExp::Int(i) => DNode::Pow(Box::new(db), Box::new(DNode::Int(i))),
        PosExp::Rat(r) => {
            if r.numer().is_one() {
                let d = r.denom();
                if d == 2i64 {
                    return DNode::Root {
                        index: None,
                        radicand: Box::new(db),
                    };
                }
                if d.partial_cmp(&2i64) == Some(Ordering::Greater) {
                    return DNode::Root {
                        index: Some(Box::new(DNode::Int(d))),
                        radicand: Box::new(db),
                    };
                }
            }
            DNode::Pow(Box::new(db), Box::new(DNode::Rat(r)))
        }
    }
}

fn display_pow(
    arena: &Arena,
    syms: &SymbolTable,
    base: ExprId,
    exp: ExprId,
    opts: DisplayOptions,
) -> DNode {
    if let Some(pos_exp) = positive_negation_of_exp(arena, exp) {
        let den = display_pow_positive_exp(arena, syms, base, pos_exp, opts);
        return DNode::Frac(Box::new(DNode::Int(Integer::one())), Box::new(den));
    }

    let db = to_display(arena, syms, base, &opts);
    if let Node::Rational(r) = arena.get(exp)
        && r.is_positive()
        && r.numer().is_one()
    {
        let d = r.denom();
        if d == 2i64 {
            return DNode::Root {
                index: None,
                radicand: Box::new(db),
            };
        }
        if d.partial_cmp(&2i64) == Some(Ordering::Greater) {
            return DNode::Root {
                index: Some(Box::new(DNode::Int(d))),
                radicand: Box::new(db),
            };
        }
    }

    let de = to_display(arena, syms, exp, &opts);
    DNode::Pow(Box::new(db), Box::new(de))
}
