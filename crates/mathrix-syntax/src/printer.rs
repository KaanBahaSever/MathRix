use mathrix_ir::{Constant, DNode, RelOp, Sign};
use mathrix_num::{DecimalRepr, Integer};

use crate::lexer::DecimalMark;

/// Formatting options for human-facing Unicode output (ADR-0008).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NumberFormat {
    /// Decimal separator (`'.'` or `','`).
    pub mark: DecimalMark,
    /// Digit count above which thin-space thousands grouping is inserted (default: `12`).
    pub group_threshold: usize,
    /// Grouping separator character (default: U+2009 THIN SPACE).
    pub group_sep: char,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self {
            mark: DecimalMark::Dot,
            group_threshold: 12,
            group_sep: '\u{2009}',
        }
    }
}

/// Prints a [`DNode`] as canonical MathRix code (always `.` decimal mark, `,` arg separator).
///
/// Guaranteed invariant: `parse(print_code(d))` lowers to an expression equivalent to `d`.
pub fn print_code(node: &DNode) -> String {
    let mut out = String::new();
    fmt_code(node, 0, &mut out);
    out
}

/// Prints a [`DNode`] as LaTeX math markup.
pub fn print_latex(node: &DNode) -> String {
    let mut out = String::new();
    fmt_latex(node, 0, &mut out);
    out
}

/// Prints a [`DNode`] as readable single-line Unicode math (e.g. `2 + 2√2`, `x² + 2x + 1`).
pub fn print_unicode(node: &DNode, fmt: &NumberFormat) -> String {
    let mut out = String::new();
    fmt_unicode(node, 0, fmt, &mut out);
    out
}

/// Formats an arbitrary-precision decimal string (ASCII digits, optional leading `-`, optional
/// `.` fraction, optional `e...` exponent) using [`NumberFormat`] (thin-space grouping above
/// `group_threshold` digits and localized decimal mark).
pub fn format_decimal_str(raw: &str, fmt: &NumberFormat) -> String {
    let (neg, rest) = if let Some(r) = raw.strip_prefix('-') {
        (true, r)
    } else {
        (false, raw)
    };
    let (mantissa, exp_part) = if let Some(idx) = rest.find(['e', 'E']) {
        (&rest[..idx], Some(&rest[idx + 1..]))
    } else {
        (rest, None)
    };
    let (int_part, frac_part) = if let Some(dot) = mantissa.find('.') {
        (&mantissa[..dot], Some(&mantissa[dot + 1..]))
    } else {
        (mantissa, None)
    };

    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if int_part.len() > fmt.group_threshold {
        group_int_digits(int_part, fmt.group_sep, &mut out);
    } else {
        out.push_str(int_part);
    }
    if let Some(frac) = frac_part {
        out.push(fmt.mark.char());
        if frac.len() > fmt.group_threshold {
            group_frac_digits(frac, fmt.group_sep, &mut out);
        } else {
            out.push_str(frac);
        }
    }
    if let Some(e) = exp_part {
        out.push_str("×10^");
        out.push_str(e);
    }
    out
}

fn group_int_digits(digits: &str, sep: char, out: &mut String) {
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(ch);
    }
}

fn group_frac_digits(digits: &str, sep: char, out: &mut String) {
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(sep);
        }
        out.push(ch);
    }
}

fn fmt_integer_unicode(i: &Integer, fmt: &NumberFormat, out: &mut String) {
    let s = i.to_string();
    let (neg, digits) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else {
        (false, s.as_str())
    };
    if neg {
        out.push('−');
    }
    if digits.len() > fmt.group_threshold {
        group_int_digits(digits, fmt.group_sep, out);
    } else {
        out.push_str(digits);
    }
}

fn fmt_decimal_repr_unicode(d: &DecimalRepr, fmt: &NumberFormat, out: &mut String) {
    let canon = d.to_canonical_string();
    out.push_str(&format_decimal_str(&canon, fmt));
}

// Precedence levels for parenthesization.
const P_REL: u8 = 10;
const P_SUM: u8 = 20;
const P_PROD: u8 = 30;
const P_UNARY: u8 = 40;
const P_POW: u8 = 50;
const P_POST: u8 = 60;

fn fmt_code(node: &DNode, parent_prec: u8, out: &mut String) {
    match node {
        DNode::Int(i) => {
            if i.is_negative() && parent_prec >= P_POW {
                out.push('(');
                out.push_str(&i.to_string());
                out.push(')');
            } else {
                out.push_str(&i.to_string());
            }
        }
        DNode::Rat(r) => {
            let need_paren = parent_prec >= P_PROD;
            if need_paren {
                out.push('(');
            }
            out.push_str(&r.numer().to_string());
            out.push('/');
            out.push_str(&r.denom().to_string());
            if need_paren {
                out.push(')');
            }
        }
        DNode::Decimal(d) => out.push_str(&d.to_canonical_string()),
        DNode::Sym(name) => out.push_str(name),
        DNode::Const(c) => out.push_str(c.code_name()),
        DNode::Neg(inner) => {
            let need_paren = parent_prec > P_UNARY;
            if need_paren {
                out.push('(');
            }
            out.push('-');
            let inner_prec = match inner.as_ref() {
                DNode::Sum(_) | DNode::Neg(_) => P_UNARY + 1,
                _ => P_UNARY,
            };
            fmt_code(inner, inner_prec, out);
            if need_paren {
                out.push(')');
            }
        }
        DNode::Sum(terms) => {
            let need_paren = parent_prec > P_SUM;
            if need_paren {
                out.push('(');
            }
            for (idx, (sign, term)) in terms.iter().enumerate() {
                if idx == 0 {
                    if *sign == Sign::Minus {
                        out.push('-');
                        fmt_code(term, P_UNARY, out);
                    } else {
                        fmt_code(term, P_SUM, out);
                    }
                } else {
                    match sign {
                        Sign::Plus => out.push_str(" + "),
                        Sign::Minus => out.push_str(" - "),
                    }
                    // Parenthesize nested Sum/Neg on RHS of subtraction.
                    let rhs_prec = if *sign == Sign::Minus {
                        P_SUM + 1
                    } else {
                        P_SUM
                    };
                    fmt_code(term, rhs_prec, out);
                }
            }
            if need_paren {
                out.push(')');
            }
        }
        DNode::Product(factors) => {
            let need_paren = parent_prec > P_PROD;
            if need_paren {
                out.push('(');
            }
            for (idx, f) in factors.iter().enumerate() {
                if idx > 0 {
                    out.push('*');
                }
                let factor_prec = if idx > 0 && matches!(f, DNode::Neg(_)) {
                    P_UNARY + 1
                } else if matches!(f, DNode::Frac(_, _)) {
                    P_PROD + 1
                } else {
                    P_PROD
                };
                fmt_code(f, factor_prec, out);
            }
            if need_paren {
                out.push(')');
            }
        }
        DNode::Frac(num, den) => {
            let need_paren = parent_prec > P_PROD;
            if need_paren {
                out.push('(');
            }
            fmt_code(num, P_PROD, out);
            out.push('/');
            // Denominator binds tighter so `a/(b*c)`, `a/(b/c)`, and `a/(-b)` stay unambiguous.
            let den_prec = if matches!(den.as_ref(), DNode::Neg(_)) {
                P_UNARY + 1
            } else {
                P_PROD + 1
            };
            fmt_code(den, den_prec, out);
            if need_paren {
                out.push(')');
            }
        }
        DNode::Root { index, radicand } => {
            if let Some(idx) = index {
                out.push_str("nthroot(");
                fmt_code(idx, 0, out);
                out.push_str(", ");
                fmt_code(radicand, 0, out);
                out.push(')');
            } else {
                out.push_str("sqrt(");
                fmt_code(radicand, 0, out);
                out.push(')');
            }
        }
        DNode::Pow(base, exp) => {
            let need_paren = parent_prec > P_POW;
            if need_paren {
                out.push('(');
            }
            // Left operand of `^` needs parens for Pow, Neg, Frac, Product, Sum, Rat.
            fmt_code(base, P_POW + 1, out);
            out.push('^');
            // Right operand: wrap sums/products/fractions/negations for clarity and round-trip.
            let exp_prec = match exp.as_ref() {
                DNode::Int(_) | DNode::Sym(_) | DNode::Const(_) | DNode::Apply { .. } => P_POW,
                _ => P_POW + 1,
            };
            fmt_code(exp, exp_prec, out);
            if need_paren {
                out.push(')');
            }
        }
        DNode::Paren(inner) => {
            out.push('(');
            fmt_code(inner, 0, out);
            out.push(')');
        }
        DNode::Apply { name, args } => {
            out.push_str(name);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                fmt_code(a, 0, out);
            }
            out.push(')');
        }
        DNode::Factorial(inner) => {
            fmt_code(inner, P_POST, out);
            out.push('!');
        }
        DNode::Rel { op, lhs, rhs } => {
            let need_paren = parent_prec >= P_REL;
            if need_paren {
                out.push('(');
            }
            fmt_code(lhs, P_REL, out);
            out.push(' ');
            out.push_str(rel_code(*op));
            out.push(' ');
            fmt_code(rhs, P_REL, out);
            if need_paren {
                out.push(')');
            }
        }
        DNode::Matrix {
            rows,
            cols,
            entries,
        } => {
            let r_cnt = usize::from(*rows);
            let c_cnt = usize::from(*cols);
            if r_cnt == 1 {
                out.push('[');
                for (c, cell) in entries.iter().enumerate() {
                    if c > 0 {
                        out.push_str(", ");
                    }
                    fmt_code(cell, 0, out);
                }
                out.push(']');
            } else {
                out.push('[');
                for r in 0..r_cnt {
                    if r > 0 {
                        out.push_str(", ");
                    }
                    out.push('[');
                    for c in 0..c_cnt {
                        if c > 0 {
                            out.push_str(", ");
                        }
                        if let Some(cell) = entries.get(r * c_cnt + c) {
                            fmt_code(cell, 0, out);
                        }
                    }
                    out.push(']');
                }
                out.push(']');
            }
        }
        DNode::Str(s) => {
            out.push('"');
            out.push_str(s);
            out.push('"');
        }
        DNode::Error(raw) => {
            out.push_str("<error:");
            out.push_str(raw);
            out.push('>');
        }
    }
}

fn fmt_latex(node: &DNode, parent_prec: u8, out: &mut String) {
    match node {
        DNode::Int(i) => out.push_str(&i.to_string()),
        DNode::Rat(r) => {
            if r.is_negative() {
                out.push('-');
            }
            let a = r.abs();
            out.push_str("\\frac{");
            out.push_str(&a.numer().to_string());
            out.push_str("}{");
            out.push_str(&a.denom().to_string());
            out.push('}');
        }
        DNode::Decimal(d) => out.push_str(&d.to_canonical_string()),
        DNode::Sym(name) => fmt_sym_latex(name, out),
        DNode::Const(c) => out.push_str(match c {
            Constant::Pi => "\\pi",
            Constant::E => "e",
            Constant::EulerGamma => "\\gamma",
            Constant::I => "i",
            Constant::Infinity => "\\infty",
            Constant::Undefined => "\\text{undefined}",
            Constant::True => "\\text{true}",
            Constant::False => "\\text{false}",
        }),
        DNode::Neg(inner) => {
            let need_paren = parent_prec >= P_POW;
            if need_paren {
                out.push_str("\\left(");
            }
            out.push('-');
            fmt_latex(inner, P_UNARY, out);
            if need_paren {
                out.push_str("\\right)");
            }
        }
        DNode::Sum(terms) => {
            let need_paren = parent_prec > P_SUM;
            if need_paren {
                out.push_str("\\left(");
            }
            for (idx, (sign, term)) in terms.iter().enumerate() {
                if idx == 0 {
                    if *sign == Sign::Minus {
                        out.push('-');
                        fmt_latex(term, P_UNARY, out);
                    } else {
                        fmt_latex(term, P_SUM, out);
                    }
                } else {
                    match sign {
                        Sign::Plus => out.push_str(" + "),
                        Sign::Minus => out.push_str(" - "),
                    }
                    let rhs_prec = if *sign == Sign::Minus {
                        P_SUM + 1
                    } else {
                        P_SUM
                    };
                    fmt_latex(term, rhs_prec, out);
                }
            }
            if need_paren {
                out.push_str("\\right)");
            }
        }
        DNode::Product(factors) => {
            let need_paren = parent_prec > P_PROD;
            if need_paren {
                out.push_str("\\left(");
            }
            for (idx, f) in factors.iter().enumerate() {
                if idx > 0 {
                    let prev = &factors[idx - 1];
                    if needs_explicit_dot(prev, f) {
                        out.push_str(" \\cdot ");
                    }
                }
                fmt_latex(f, P_PROD, out);
            }
            if need_paren {
                out.push_str("\\right)");
            }
        }
        DNode::Frac(num, den) => {
            out.push_str("\\frac{");
            fmt_latex(num, 0, out);
            out.push_str("}{");
            fmt_latex(den, 0, out);
            out.push('}');
        }
        DNode::Root { index, radicand } => {
            out.push_str("\\sqrt");
            if let Some(idx) = index {
                out.push('[');
                fmt_latex(idx, 0, out);
                out.push(']');
            }
            out.push('{');
            fmt_latex(radicand, 0, out);
            out.push('}');
        }
        DNode::Pow(base, exp) => {
            let need_paren = parent_prec > P_POW;
            if need_paren {
                out.push_str("\\left(");
            }
            fmt_latex(base, P_POW + 1, out);
            out.push_str("^{");
            fmt_latex(exp, 0, out);
            out.push('}');
            if need_paren {
                out.push_str("\\right)");
            }
        }
        DNode::Paren(inner) => {
            out.push_str("\\left(");
            fmt_latex(inner, 0, out);
            out.push_str("\\right)");
        }
        DNode::Apply { name, args } => {
            if name == "abs" && args.len() == 1 {
                out.push_str("\\left|");
                fmt_latex(&args[0], 0, out);
                out.push_str("\\right|");
                return;
            }
            if name == "list" {
                out.push_str("\\left[");
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    fmt_latex(a, 0, out);
                }
                out.push_str("\\right]");
                return;
            }
            if (name == "limit" || name == "lim") && (args.len() == 3 || args.len() == 4) {
                out.push_str("\\lim_{");
                fmt_latex(&args[1], 0, out);
                out.push_str(" \\to ");
                fmt_latex(&args[2], 0, out);
                if let Some(dir_sup) = args.get(3).and_then(limit_dir_sign) {
                    out.push('^');
                    out.push(dir_sup);
                }
                out.push_str("} ");
                fmt_latex(&args[0], P_PROD, out);
                return;
            }
            if (name == "integrate" || name == "int") && (args.len() == 2 || args.len() == 4) {
                out.push_str("\\int");
                if args.len() == 4 {
                    out.push_str("_{");
                    fmt_latex(&args[2], 0, out);
                    out.push_str("}^{");
                    fmt_latex(&args[3], 0, out);
                    out.push('}');
                }
                out.push(' ');
                fmt_latex(&args[0], P_PROD, out);
                out.push_str(" \\, d");
                fmt_latex(&args[1], 0, out);
                return;
            }
            match name.as_str() {
                "sin" | "cos" | "tan" | "cot" | "sinh" | "cosh" | "tanh" | "exp" | "ln" | "log" => {
                    out.push('\\');
                    out.push_str(name);
                }
                "asin" => out.push_str("\\arcsin"),
                "acos" => out.push_str("\\arccos"),
                "atan" => out.push_str("\\arctan"),
                _ => {
                    out.push_str("\\operatorname{");
                    out.push_str(name);
                    out.push('}');
                }
            }
            out.push_str("\\left(");
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                fmt_latex(a, 0, out);
            }
            out.push_str("\\right)");
        }
        DNode::Factorial(inner) => {
            fmt_latex(inner, P_POST, out);
            out.push('!');
        }
        DNode::Rel { op, lhs, rhs } => {
            fmt_latex(lhs, P_REL, out);
            out.push(' ');
            out.push_str(match op {
                RelOp::Eq => "=",
                RelOp::Ne => "\\neq",
                RelOp::Lt => "<",
                RelOp::Le => "\\le",
                RelOp::Gt => ">",
                RelOp::Ge => "\\ge",
            });
            out.push(' ');
            fmt_latex(rhs, P_REL, out);
        }
        DNode::Matrix {
            rows,
            cols,
            entries,
        } => {
            let r_cnt = usize::from(*rows);
            let c_cnt = usize::from(*cols);
            out.push_str("\\begin{bmatrix}");
            for r in 0..r_cnt {
                if r > 0 {
                    out.push_str(" \\\\ ");
                }
                for c in 0..c_cnt {
                    if c > 0 {
                        out.push_str(" & ");
                    }
                    if let Some(cell) = entries.get(r * c_cnt + c) {
                        fmt_latex(cell, 0, out);
                    }
                }
            }
            out.push_str("\\end{bmatrix}");
        }
        DNode::Str(s) => {
            out.push_str("\\text{");
            out.push_str(s);
            out.push('}');
        }
        DNode::Error(raw) => {
            out.push_str("\\text{");
            out.push_str(raw);
            out.push('}');
        }
    }
}

fn fmt_unicode(node: &DNode, parent_prec: u8, fmt: &NumberFormat, out: &mut String) {
    match node {
        DNode::Int(i) => {
            let need_paren = i.is_negative() && parent_prec >= P_POW;
            if need_paren {
                out.push('(');
            }
            fmt_integer_unicode(i, fmt, out);
            if need_paren {
                out.push(')');
            }
        }
        DNode::Rat(r) => {
            let need_paren = parent_prec >= P_PROD;
            if need_paren {
                out.push('(');
            }
            fmt_integer_unicode(&r.numer(), fmt, out);
            out.push('/');
            fmt_integer_unicode(&r.denom(), fmt, out);
            if need_paren {
                out.push(')');
            }
        }
        DNode::Decimal(d) => fmt_decimal_repr_unicode(d, fmt, out),
        DNode::Sym(name) => out.push_str(name),
        DNode::Const(c) => out.push_str(match c {
            Constant::Pi => "π",
            Constant::E => "e",
            Constant::EulerGamma => "γ",
            Constant::I => "i",
            Constant::Infinity => "∞",
            Constant::Undefined => "undefined",
            Constant::True => "true",
            Constant::False => "false",
        }),
        DNode::Neg(inner) => {
            let need_paren = parent_prec >= P_POW;
            if need_paren {
                out.push('(');
            }
            out.push('−');
            fmt_unicode(inner, P_UNARY, fmt, out);
            if need_paren {
                out.push(')');
            }
        }
        DNode::Sum(terms) => {
            let need_paren = parent_prec > P_SUM;
            if need_paren {
                out.push('(');
            }
            for (idx, (sign, term)) in terms.iter().enumerate() {
                if idx == 0 {
                    if *sign == Sign::Minus {
                        out.push('−');
                        fmt_unicode(term, P_UNARY, fmt, out);
                    } else {
                        fmt_unicode(term, P_SUM, fmt, out);
                    }
                } else {
                    match sign {
                        Sign::Plus => out.push_str(" + "),
                        Sign::Minus => out.push_str(" − "),
                    }
                    let rhs_prec = if *sign == Sign::Minus {
                        P_SUM + 1
                    } else {
                        P_SUM
                    };
                    fmt_unicode(term, rhs_prec, fmt, out);
                }
            }
            if need_paren {
                out.push(')');
            }
        }
        DNode::Product(factors) => {
            let need_paren = parent_prec > P_PROD;
            if need_paren {
                out.push('(');
            }
            for (idx, f) in factors.iter().enumerate() {
                if idx > 0 {
                    let prev = &factors[idx - 1];
                    if needs_explicit_dot(prev, f) {
                        out.push('·');
                    }
                }
                fmt_unicode(f, P_PROD, fmt, out);
            }
            if need_paren {
                out.push(')');
            }
        }
        DNode::Frac(num, den) => {
            let need_paren = parent_prec > P_PROD;
            if need_paren {
                out.push('(');
            }
            fmt_unicode(num, P_PROD, fmt, out);
            out.push('/');
            fmt_unicode(den, P_PROD + 1, fmt, out);
            if need_paren {
                out.push(')');
            }
        }
        DNode::Root { index, radicand } => {
            if let Some(idx) = index {
                if let DNode::Int(n) = idx.as_ref()
                    && *n == 3i64
                {
                    out.push('∛');
                } else {
                    out.push_str("root(");
                    fmt_unicode(idx, 0, fmt, out);
                    out.push_str(", ");
                    fmt_unicode(radicand, 0, fmt, out);
                    out.push(')');
                    return;
                }
            } else {
                out.push('√');
            }
            let simple_rad = matches!(
                radicand.as_ref(),
                DNode::Int(_) | DNode::Sym(_) | DNode::Const(_)
            );
            if simple_rad {
                fmt_unicode(radicand, P_POW, fmt, out);
            } else {
                out.push('(');
                fmt_unicode(radicand, 0, fmt, out);
                out.push(')');
            }
        }
        DNode::Pow(base, exp) => {
            let need_paren = parent_prec > P_POW;
            if need_paren {
                out.push('(');
            }
            fmt_unicode(base, P_POW + 1, fmt, out);
            if let DNode::Int(n) = exp.as_ref()
                && let Some(sup) = int_to_superscript(n)
            {
                out.push_str(&sup);
            } else {
                out.push('^');
                fmt_unicode(exp, P_POW + 1, fmt, out);
            }
            if need_paren {
                out.push(')');
            }
        }
        DNode::Paren(inner) => {
            out.push('(');
            fmt_unicode(inner, 0, fmt, out);
            out.push(')');
        }
        DNode::Apply { name, args } => {
            if name == "abs" && args.len() == 1 {
                out.push('|');
                fmt_unicode(&args[0], 0, fmt, out);
                out.push('|');
                return;
            }
            if name == "list" {
                out.push('[');
                let sep = if fmt.mark == DecimalMark::Comma {
                    "; "
                } else {
                    ", "
                };
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(sep);
                    }
                    fmt_unicode(a, 0, fmt, out);
                }
                out.push(']');
                return;
            }
            if (name == "limit" || name == "lim") && (args.len() == 3 || args.len() == 4) {
                out.push_str("lim_(");
                fmt_unicode(&args[1], 0, fmt, out);
                out.push_str(" → ");
                fmt_unicode(&args[2], 0, fmt, out);
                if let Some(dir_sup) = args.get(3).and_then(limit_dir_sign) {
                    out.push(if dir_sup == '+' { '⁺' } else { '⁻' });
                }
                out.push_str(") ");
                fmt_unicode(&args[0], P_PROD, fmt, out);
                return;
            }
            if (name == "integrate" || name == "int") && (args.len() == 2 || args.len() == 4) {
                out.push('∫');
                if args.len() == 4 {
                    out.push_str("_(");
                    fmt_unicode(&args[2], 0, fmt, out);
                    out.push_str(")^(");
                    fmt_unicode(&args[3], 0, fmt, out);
                    out.push(')');
                }
                out.push(' ');
                fmt_unicode(&args[0], P_PROD, fmt, out);
                out.push_str(" d");
                fmt_unicode(&args[1], 0, fmt, out);
                return;
            }
            out.push_str(name);
            out.push('(');
            let sep = if fmt.mark == DecimalMark::Comma {
                "; "
            } else {
                ", "
            };
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(sep);
                }
                fmt_unicode(a, 0, fmt, out);
            }
            out.push(')');
        }
        DNode::Factorial(inner) => {
            fmt_unicode(inner, P_POST, fmt, out);
            out.push('!');
        }
        DNode::Rel { op, lhs, rhs } => {
            fmt_unicode(lhs, P_REL, fmt, out);
            out.push(' ');
            out.push_str(match op {
                RelOp::Eq => "=",
                RelOp::Ne => "≠",
                RelOp::Lt => "<",
                RelOp::Le => "≤",
                RelOp::Gt => ">",
                RelOp::Ge => "≥",
            });
            out.push(' ');
            fmt_unicode(rhs, P_REL, fmt, out);
        }
        DNode::Matrix {
            rows,
            cols,
            entries,
        } => {
            let r_cnt = usize::from(*rows);
            let c_cnt = usize::from(*cols);
            let sep = if fmt.mark == DecimalMark::Comma {
                "; "
            } else {
                ", "
            };
            if r_cnt == 1 {
                out.push('[');
                for (c, cell) in entries.iter().enumerate() {
                    if c > 0 {
                        out.push_str(sep);
                    }
                    fmt_unicode(cell, 0, fmt, out);
                }
                out.push(']');
            } else {
                out.push('[');
                for r in 0..r_cnt {
                    if r > 0 {
                        out.push_str(sep);
                    }
                    out.push('[');
                    for c in 0..c_cnt {
                        if c > 0 {
                            out.push_str(sep);
                        }
                        if let Some(cell) = entries.get(r * c_cnt + c) {
                            fmt_unicode(cell, 0, fmt, out);
                        }
                    }
                    out.push(']');
                }
                out.push(']');
            }
        }
        DNode::Str(s) => {
            out.push('"');
            out.push_str(s);
            out.push('"');
        }
        DNode::Error(raw) => out.push_str(raw),
    }
}

fn limit_dir_sign(node: &DNode) -> Option<char> {
    match node {
        DNode::Sym(s) if matches!(s.to_ascii_lowercase().as_str(), "plus" | "right" | "+") => {
            Some('+')
        }
        DNode::Sym(s) if matches!(s.to_ascii_lowercase().as_str(), "minus" | "left" | "-") => {
            Some('-')
        }
        DNode::Int(i) if i.is_positive() => Some('+'),
        DNode::Neg(inner) if matches!(inner.as_ref(), DNode::Int(i) if i.is_positive()) => {
            Some('-')
        }
        _ => None,
    }
}

fn needs_explicit_dot(prev: &DNode, next: &DNode) -> bool {
    match (prev, next) {
        (DNode::Int(_) | DNode::Decimal(_), DNode::Int(_) | DNode::Rat(_) | DNode::Decimal(_))
        | (DNode::Sym(_), DNode::Sym(_))
        | (DNode::Const(_), DNode::Const(_) | DNode::Sym(_))
        | (DNode::Root { .. }, DNode::Int(_) | DNode::Root { .. }) => true,
        (DNode::Int(_), DNode::Pow(base, _)) => matches!(base.as_ref(), DNode::Int(_)),
        _ => false,
    }
}

fn fmt_sym_latex(name: &str, out: &mut String) {
    if let Some((head, sub)) = name.split_once('_') {
        out.push_str(head);
        out.push_str("_{");
        out.push_str(sub);
        out.push('}');
    } else {
        out.push_str(name);
    }
}

fn rel_code(op: RelOp) -> &'static str {
    match op {
        RelOp::Eq => "=",
        RelOp::Ne => "!=",
        RelOp::Lt => "<",
        RelOp::Le => "<=",
        RelOp::Gt => ">",
        RelOp::Ge => ">=",
    }
}

fn int_to_superscript(n: &Integer) -> Option<String> {
    let val = n.to_i64()?;
    if !(-999..=999).contains(&val) {
        return None;
    }
    let s = val.to_string();
    let mut out = String::with_capacity(s.len() * 3);
    for ch in s.chars() {
        let sup = match ch {
            '-' => '⁻',
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            '9' => '⁹',
            _ => return None,
        };
        out.push(sup);
    }
    Some(out)
}
