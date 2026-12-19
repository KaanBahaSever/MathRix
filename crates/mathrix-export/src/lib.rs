#![forbid(unsafe_code)]

//! Deterministic multi-format exporter (`MIT OR Apache-2.0`) for MathRix.
//!
//! Strictly permissive (`MIT OR Apache-2.0`, zero GPUI, zero GPL) so downstream notebooks,
//! scientific pipelines, CLI workflows, and rocket/engineering tools can export expressions and
//! `.mathrix` worksheets into:
//! - **LaTeX** (`\frac{...}{...}`, `\sqrt{...}`, `\binom{n}{k}`),
//! - **Typst** (`frac(a, b)`, `sqrt(x)`, `root(n, x)`, `binom(n, k)`, `pi`, `theta`),
//! - **Markdown** (`$$...$$` display math blocks),
//! - **HTML + Presentation MathML** (standalone UTF-8 HTML5 with `<math>`),
//! - **2D Math SVG** (via [`mathrix_mathlayout::layout_to_svg`]),
//! - **High-DPI `STIX Two Math` PNG** ([`export_expr_png`], [`export_worksheet_png`]),
//! - **Infinite-zoom Vector PDF 1.4** ([`export_expr_pdf`], [`export_worksheet_pdf`]),
//! - **3D Surface Mesh Wavefront OBJ & STL** ([`export_surface_obj`], [`export_surface_stl`],
//!   [`export_surface_stl_binary`]),
//! - **Compressed `*.mathrixz` Archive** ([`export_mathrixz`], [`import_mathrixz`]),
//! - **CSV** (numeric curve samples via `mathrix-eval-vm` or tabular worksheet summary),
//! - **JSON** (structured canonical export payload).

pub mod binary;

use std::fmt::Write as _;

pub use binary::{
    SurfaceGridConfig, export_expr_pdf, export_expr_png, export_mathrixz, export_surface_obj,
    export_surface_stl, export_surface_stl_binary, export_worksheet_pdf, export_worksheet_png,
    import_mathrixz,
};

use mathrix_eval_vm::Program;
use mathrix_ir::{
    Arena, Constant, DNode, DisplayOptions, EvalContext, RelOp, Sign, SymbolTable, lower,
    to_display,
};
use mathrix_mathlayout::{MathMetrics, layout_dnode, layout_to_svg};
use mathrix_proto::{CellKindDto, WorksheetDoc};
use mathrix_syntax::{ParseConfig, parse, print_latex};
use serde::Serialize;
use thiserror::Error;

/// Supported deterministic export formats.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    /// Raw LaTeX mathematical expression or document section.
    Latex,
    /// Native Typst mathematical syntax (`frac`, `sqrt`, `binom`, `pi`, `theta`).
    Typst,
    /// GitHub/Pandoc-compatible Markdown with `$$...$$` display equations.
    Markdown,
    /// Standalone UTF-8 HTML5 document with real Presentation MathML (`<math>`).
    HtmlMathMl,
    /// Standalone 2D mathematical vector SVG produced by `mathrix-mathlayout`.
    Svg,
    /// Comma-separated values (`x,y` sampled points for an expression, or cell table for worksheets).
    Csv,
    /// Structured UTF-8 JSON payload.
    Json,
    /// High-DPI anti-aliased `STIX Two Math` PNG raster image.
    Png,
    /// Pure-Rust infinite-zoom vector PDF 1.4 document with embedded `STIX Two Math` glyph paths.
    Pdf,
    /// 3D Wavefront OBJ surface mesh (`z = f(x, y)`).
    Obj,
    /// 3D ASCII STL surface mesh (`z = f(x, y)`).
    Stl,
    /// Gzip-compressed `.mathrixz` worksheet archive.
    Mathrixz,
}

impl ExportFormat {
    /// Canonical file extension (without leading dot).
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Latex => "tex",
            Self::Typst => "typ",
            Self::Markdown => "md",
            Self::HtmlMathMl => "html",
            Self::Svg => "svg",
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Png => "png",
            Self::Pdf => "pdf",
            Self::Obj => "obj",
            Self::Stl => "stl",
            Self::Mathrixz => "mathrixz",
        }
    }
}

/// Errors produced during deterministic export.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ExportError {
    /// Input mathematical expression could not be parsed cleanly.
    #[error("syntax error while parsing expression: {0}")]
    Parse(String),
    /// Expression failed IR lowering.
    #[error("lowering error: {0}")]
    Lower(String),
    /// Expression cannot be sampled numerically as a 1D curve for CSV export.
    #[error("CSV sampling error: {0}")]
    Sample(String),
    /// Serialization error.
    #[error("serialization error: {0}")]
    Serialize(String),
}

/// Parses and lowers a canonical dot-decimal MathRix expression into [`DNode`].
pub fn parse_to_dnode(code: &str) -> Result<DNode, ExportError> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Err(ExportError::Parse("empty expression".to_owned()));
    }
    let parsed = parse(trimmed, &ParseConfig::default());
    if parsed.ast.has_errors() {
        let msg = parsed
            .diagnostics
            .first()
            .map_or_else(|| "invalid syntax".to_owned(), |d| d.message.clone());
        return Err(ExportError::Parse(msg));
    }
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx)
        .map_err(|e| ExportError::Lower(e.to_string()))?;
    Ok(to_display(&arena, &syms, id, &DisplayOptions::default()))
}

/// Formats a [`DNode`] as clean LaTeX (`\frac`, `\sqrt`, `\binom`, etc.).
pub fn to_latex(node: &DNode) -> String {
    match node {
        DNode::Apply { name, args } if name == "comb" && args.len() == 2 => {
            format!(
                r"\binom{{{}}}{{{}}}",
                to_latex(&args[0]),
                to_latex(&args[1])
            )
        }
        DNode::Apply { name, args } if name == "perm" && args.len() == 2 => {
            format!(
                r"P\left({}, {}\right)",
                to_latex(&args[0]),
                to_latex(&args[1])
            )
        }
        _ => print_latex(node),
    }
}

/// Formats a [`DNode`] into genuine Typst math syntax (`frac`, `sqrt`, `root`, `binom`, `pi`, `theta`).
pub fn to_typst(node: &DNode) -> String {
    typst_node(node, 0)
}

const TP_REL: u8 = 10;
const TP_SUM: u8 = 20;
const TP_PROD: u8 = 30;
const TP_UNARY: u8 = 40;
const TP_POW: u8 = 50;

fn typst_node(node: &DNode, parent_prec: u8) -> String {
    let wrap = |s: String, prec: u8| -> String {
        if prec < parent_prec {
            format!("({s})")
        } else {
            s
        }
    };

    match node {
        DNode::Int(i) => i.to_string(),
        DNode::Rat(r) => format!("frac({}, {})", r.numer(), r.denom()),
        DNode::Decimal(d) => d.to_canonical_string(),
        DNode::Sym(name) => typst_ident(name),
        DNode::Const(c) => match c {
            Constant::Pi => "pi".to_owned(),
            Constant::E => "e".to_owned(),
            Constant::I => "i".to_owned(),
            Constant::EulerGamma => "gamma".to_owned(),
            Constant::Infinity => "infinity".to_owned(),
            Constant::Undefined => r#""undefined""#.to_owned(),
            Constant::True => r#""true""#.to_owned(),
            Constant::False => r#""false""#.to_owned(),
        },
        DNode::Neg(inner) => wrap(format!("-{}", typst_node(inner, TP_UNARY)), TP_UNARY),
        DNode::Sum(terms) => {
            let mut out = String::new();
            for (idx, (sign, t)) in terms.iter().enumerate() {
                if idx == 0 {
                    if *sign == Sign::Minus {
                        out.push('-');
                        out.push_str(&typst_node(t, TP_UNARY));
                    } else {
                        out.push_str(&typst_node(t, TP_SUM));
                    }
                } else {
                    match sign {
                        Sign::Plus => out.push_str(" + "),
                        Sign::Minus => out.push_str(" - "),
                    }
                    let prec = if *sign == Sign::Minus {
                        TP_SUM + 1
                    } else {
                        TP_SUM
                    };
                    out.push_str(&typst_node(t, prec));
                }
            }
            wrap(out, TP_SUM)
        }
        DNode::Product(factors) => {
            let parts: Vec<String> = factors.iter().map(|f| typst_node(f, TP_PROD)).collect();
            wrap(parts.join(" dot.c "), TP_PROD)
        }
        DNode::Frac(n, d) => {
            let s = format!("frac({}, {})", typst_node(n, 0), typst_node(d, 0));
            if parent_prec >= TP_POW {
                format!("({s})")
            } else {
                s
            }
        }
        DNode::Root { index, radicand } => match index {
            None => format!("sqrt({})", typst_node(radicand, 0)),
            Some(idx) => format!("root({}, {})", typst_node(idx, 0), typst_node(radicand, 0)),
        },
        DNode::Pow(base, exp) => {
            let b = typst_node(base, TP_POW + 1);
            let e = typst_node(exp, 0);
            let e_fmt = if e.chars().all(|c| c.is_ascii_alphanumeric()) {
                e
            } else {
                format!("({e})")
            };
            wrap(format!("{b}^{e_fmt}"), TP_POW)
        }
        DNode::Paren(inner) => format!("({})", typst_node(inner, 0)),
        DNode::Apply { name, args } => {
            let low = name.to_ascii_lowercase();
            match (low.as_str(), args.as_slice()) {
                ("abs", [x]) => format!("abs({})", typst_node(x, 0)),
                ("comb", [n, k]) => format!("binom({}, {})", typst_node(n, 0), typst_node(k, 0)),
                ("perm", [n, k]) => format!("P({}, {})", typst_node(n, 0), typst_node(k, 0)),
                ("sqrt", [x]) => format!("sqrt({})", typst_node(x, 0)),
                ("cbrt", [x]) => format!("root(3, {})", typst_node(x, 0)),
                ("nthroot", [n, x]) => {
                    format!("root({}, {})", typst_node(n, 0), typst_node(x, 0))
                }
                ("log", [b, x]) => format!("log_({})({})", typst_node(b, 0), typst_node(x, 0)),
                ("list", items) => {
                    let joined: Vec<String> = items.iter().map(|a| typst_node(a, 0)).collect();
                    format!("[{}]", joined.join(", "))
                }
                ("limit" | "lim", [expr, var, pt]) => format!(
                    "lim_({} -> {}) {}",
                    typst_node(var, 0),
                    typst_node(pt, 0),
                    typst_node(expr, TP_PROD)
                ),
                ("limit" | "lim", [expr, var, pt, dir]) => {
                    let suffix =
                        export_limit_dir_sign(dir).map_or_else(String::new, |s| format!("^{s}"));
                    format!(
                        "lim_({} -> {}{suffix}) {}",
                        typst_node(var, 0),
                        typst_node(pt, 0),
                        typst_node(expr, TP_PROD)
                    )
                }
                ("integrate" | "int", [expr, var]) => format!(
                    "integral {} dif {}",
                    typst_node(expr, TP_PROD),
                    typst_node(var, 0)
                ),
                ("integrate" | "int", [expr, var, a, b]) => format!(
                    "integral_({})^({}) {} dif {}",
                    typst_node(a, 0),
                    typst_node(b, 0),
                    typst_node(expr, TP_PROD),
                    typst_node(var, 0)
                ),
                ("asin", [x]) => format!("arcsin({})", typst_node(x, 0)),
                ("acos", [x]) => format!("arccos({})", typst_node(x, 0)),
                ("atan", [x]) => format!("arctan({})", typst_node(x, 0)),
                _ => {
                    let head = match low.as_str() {
                        "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "sinh" | "cosh"
                        | "tanh" | "ln" | "log" | "exp" | "det" | "gcd" | "lcm" | "min" | "max"
                        | "lim" => low,
                        _ => format!(r#"op("{name}")"#),
                    };
                    let joined: Vec<String> = args.iter().map(|a| typst_node(a, 0)).collect();
                    format!("{head}({})", joined.join(", "))
                }
            }
        }
        DNode::Factorial(inner) => format!("{}!", typst_node(inner, TP_POW + 1)),
        DNode::Rel { op, lhs, rhs } => {
            let op_s = match op {
                RelOp::Eq => "=",
                RelOp::Ne => "!=",
                RelOp::Lt => "<",
                RelOp::Le => "<=",
                RelOp::Gt => ">",
                RelOp::Ge => ">=",
            };
            wrap(
                format!(
                    "{} {op_s} {}",
                    typst_node(lhs, TP_REL),
                    typst_node(rhs, TP_REL)
                ),
                TP_REL,
            )
        }
        DNode::Matrix {
            rows,
            cols,
            entries,
        } => {
            let r_cnt = usize::from(*rows);
            let c_cnt = usize::from(*cols);
            let mut row_strs = Vec::with_capacity(r_cnt);
            for r in 0..r_cnt {
                let mut cols_s = Vec::with_capacity(c_cnt);
                for c in 0..c_cnt {
                    if let Some(cell) = entries.get(r * c_cnt + c) {
                        cols_s.push(typst_node(cell, 0));
                    }
                }
                row_strs.push(cols_s.join(", "));
            }
            format!("mat({})", row_strs.join("; "))
        }
        DNode::Str(s) => format!(r#""{}""#, s.replace('"', r#"\""#)),
        DNode::Error(raw) => format!(r#""{}""#, raw.replace('"', r#"\""#)),
    }
}

fn export_limit_dir_sign(node: &DNode) -> Option<&'static str> {
    match node {
        DNode::Sym(s) if matches!(s.to_ascii_lowercase().as_str(), "plus" | "right" | "+") => {
            Some("+")
        }
        DNode::Sym(s) if matches!(s.to_ascii_lowercase().as_str(), "minus" | "left" | "-") => {
            Some("-")
        }
        DNode::Int(i) if i.is_positive() => Some("+"),
        DNode::Neg(inner) if matches!(inner.as_ref(), DNode::Int(i) if i.is_positive()) => {
            Some("-")
        }
        _ => None,
    }
}

fn typst_ident(name: &str) -> String {
    match name {
        "α" => "alpha".to_owned(),
        "β" => "beta".to_owned(),
        "γ" => "gamma".to_owned(),
        "δ" => "delta".to_owned(),
        "θ" => "theta".to_owned(),
        "λ" => "lambda".to_owned(),
        "π" => "pi".to_owned(),
        "φ" => "phi".to_owned(),
        "ω" => "omega".to_owned(),
        _ => name.to_owned(),
    }
}

/// Formats a [`DNode`] as standalone Presentation MathML (`<math display="block">...</math>`).
pub fn to_mathml(node: &DNode) -> String {
    format!(
        r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="block">{}</math>"#,
        mathml_node(node, 0)
    )
}

fn mathml_node(node: &DNode, parent_prec: u8) -> String {
    let wrap = |inner: String, prec: u8| -> String {
        if prec < parent_prec {
            format!("<mrow><mo>(</mo>{inner}<mo>)</mo></mrow>")
        } else {
            inner
        }
    };

    match node {
        DNode::Int(i) => format!("<mn>{}</mn>", escape_xml(&i.to_string())),
        DNode::Rat(r) => format!(
            "<mfrac><mn>{}</mn><mn>{}</mn></mfrac>",
            escape_xml(&r.numer().to_string()),
            escape_xml(&r.denom().to_string())
        ),
        DNode::Decimal(d) => format!("<mn>{}</mn>", escape_xml(&d.to_canonical_string())),
        DNode::Sym(s) => format!("<mi>{}</mi>", escape_xml(s)),
        DNode::Const(c) => match c {
            Constant::Pi => "<mi>π</mi>".to_owned(),
            Constant::E => "<mi>e</mi>".to_owned(),
            Constant::I => "<mi>i</mi>".to_owned(),
            Constant::EulerGamma => "<mi>γ</mi>".to_owned(),
            Constant::Infinity => "<mi>∞</mi>".to_owned(),
            Constant::Undefined => "<mtext>undefined</mtext>".to_owned(),
            Constant::True => "<mtext>true</mtext>".to_owned(),
            Constant::False => "<mtext>false</mtext>".to_owned(),
        },
        DNode::Neg(inner) => wrap(
            format!("<mrow><mo>−</mo>{}</mrow>", mathml_node(inner, TP_UNARY)),
            TP_UNARY,
        ),
        DNode::Sum(terms) => {
            let mut out = String::from("<mrow>");
            for (idx, (sign, t)) in terms.iter().enumerate() {
                if idx == 0 {
                    if *sign == Sign::Minus {
                        out.push_str("<mo>−</mo>");
                        out.push_str(&mathml_node(t, TP_UNARY));
                    } else {
                        out.push_str(&mathml_node(t, TP_SUM));
                    }
                } else {
                    match sign {
                        Sign::Plus => out.push_str("<mo>+</mo>"),
                        Sign::Minus => out.push_str("<mo>−</mo>"),
                    }
                    out.push_str(&mathml_node(
                        t,
                        if *sign == Sign::Minus {
                            TP_SUM + 1
                        } else {
                            TP_SUM
                        },
                    ));
                }
            }
            out.push_str("</mrow>");
            wrap(out, TP_SUM)
        }
        DNode::Product(factors) => {
            let mut out = String::from("<mrow>");
            for (i, f) in factors.iter().enumerate() {
                if i > 0 {
                    out.push_str("<mo>·</mo>");
                }
                out.push_str(&mathml_node(f, TP_PROD));
            }
            out.push_str("</mrow>");
            wrap(out, TP_PROD)
        }
        DNode::Frac(n, d) => format!("<mfrac>{}{}</mfrac>", mathml_node(n, 0), mathml_node(d, 0)),
        DNode::Root { index, radicand } => match index {
            None => format!("<msqrt>{}</msqrt>", mathml_node(radicand, 0)),
            Some(idx) => format!(
                "<mroot>{}{}</mroot>",
                mathml_node(radicand, 0),
                mathml_node(idx, 0)
            ),
        },
        DNode::Pow(base, exp) => format!(
            "<msup>{}{}</msup>",
            mathml_node(base, TP_POW + 1),
            mathml_node(exp, 0)
        ),
        DNode::Paren(inner) => {
            format!("<mrow><mo>(</mo>{}<mo>)</mo></mrow>", mathml_node(inner, 0))
        }
        DNode::Apply { name, args } => {
            let low = name.to_ascii_lowercase();
            match (low.as_str(), args.as_slice()) {
                ("abs", [x]) => {
                    format!("<mrow><mo>|</mo>{}<mo>|</mo></mrow>", mathml_node(x, 0))
                }
                ("comb", [n, k]) => format!(
                    r#"<mrow><mo>(</mo><mfrac linethickness="0">{}{}</mfrac><mo>)</mo></mrow>"#,
                    mathml_node(n, 0),
                    mathml_node(k, 0)
                ),
                ("list", items) => {
                    let mut out = String::from("<mrow><mo>[</mo>");
                    for (i, a) in items.iter().enumerate() {
                        if i > 0 {
                            out.push_str("<mo>,</mo>");
                        }
                        out.push_str(&mathml_node(a, 0));
                    }
                    out.push_str("<mo>]</mo></mrow>");
                    out
                }
                ("limit" | "lim", [expr, var, pt]) => format!(
                    "<mrow><munder><mo>lim</mo><mrow>{}<mo>→</mo>{}</mrow></munder>{}</mrow>",
                    mathml_node(var, 0),
                    mathml_node(pt, 0),
                    mathml_node(expr, TP_PROD)
                ),
                ("limit" | "lim", [expr, var, pt, dir]) => {
                    let pt_ml = if let Some(s) = export_limit_dir_sign(dir) {
                        format!("<msup>{}<mo>{s}</mo></msup>", mathml_node(pt, 0))
                    } else {
                        mathml_node(pt, 0)
                    };
                    format!(
                        "<mrow><munder><mo>lim</mo><mrow>{}<mo>→</mo>{pt_ml}</mrow></munder>{}</mrow>",
                        mathml_node(var, 0),
                        mathml_node(expr, TP_PROD)
                    )
                }
                ("integrate" | "int", [expr, var]) => format!(
                    r#"<mrow><mo>∫</mo>{}<mspace width="0.17em"/><mi mathvariant="normal">d</mi>{}</mrow>"#,
                    mathml_node(expr, TP_PROD),
                    mathml_node(var, 0)
                ),
                ("integrate" | "int", [expr, var, a, b]) => format!(
                    r#"<mrow><msubsup><mo>∫</mo>{}{}</msubsup>{}<mspace width="0.17em"/><mi mathvariant="normal">d</mi>{}</mrow>"#,
                    mathml_node(a, 0),
                    mathml_node(b, 0),
                    mathml_node(expr, TP_PROD),
                    mathml_node(var, 0)
                ),
                _ => {
                    let mut out = format!("<mrow><mi>{}</mi><mo>(</mo>", escape_xml(name));
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            out.push_str("<mo>,</mo>");
                        }
                        out.push_str(&mathml_node(a, 0));
                    }
                    out.push_str("<mo>)</mo></mrow>");
                    out
                }
            }
        }
        DNode::Factorial(inner) => {
            format!("<mrow>{}<mo>!</mo></mrow>", mathml_node(inner, TP_POW + 1))
        }
        DNode::Rel { op, lhs, rhs } => {
            let sym = match op {
                RelOp::Eq => "=",
                RelOp::Ne => "≠",
                RelOp::Lt => "&lt;",
                RelOp::Le => "≤",
                RelOp::Gt => "&gt;",
                RelOp::Ge => "≥",
            };
            wrap(
                format!(
                    "<mrow>{}<mo>{sym}</mo>{}</mrow>",
                    mathml_node(lhs, TP_REL),
                    mathml_node(rhs, TP_REL)
                ),
                TP_REL,
            )
        }
        DNode::Matrix {
            rows,
            cols,
            entries,
        } => {
            let r_cnt = usize::from(*rows);
            let c_cnt = usize::from(*cols);
            let mut out = String::from("<mrow><mo>[</mo><mtable>");
            for r in 0..r_cnt {
                out.push_str("<mtr>");
                for c in 0..c_cnt {
                    out.push_str("<mtd>");
                    if let Some(cell) = entries.get(r * c_cnt + c) {
                        out.push_str(&mathml_node(cell, 0));
                    }
                    out.push_str("</mtd>");
                }
                out.push_str("</mtr>");
            }
            out.push_str("</mtable><mo>]</mo></mrow>");
            out
        }
        DNode::Str(s) => format!("<mtext>\"{}\"</mtext>", escape_xml(s)),
        DNode::Error(raw) => format!("<merror><mtext>{}</mtext></merror>", escape_xml(raw)),
    }
}

/// Renders a [`DNode`] to standalone 2D vector SVG via [`mathrix_mathlayout::layout_to_svg`].
pub fn to_svg(node: &DNode, font_size: f32, fg_hex: &str, op_hex: &str) -> String {
    let metrics = MathMetrics::stix_two_math();
    let mbox = layout_dnode(node, font_size, &metrics);
    layout_to_svg(&mbox, fg_hex, op_hex)
}

#[derive(Serialize)]
struct ExprJsonExport {
    schema_version: &'static str,
    input: String,
    latex: String,
    typst: String,
    mathml: String,
}

/// Exports a single MathRix expression string to the requested deterministic [`ExportFormat`].
pub fn export_expression(code: &str, format: ExportFormat) -> Result<String, ExportError> {
    let dnode = parse_to_dnode(code)?;
    match format {
        ExportFormat::Latex => Ok(to_latex(&dnode)),
        ExportFormat::Typst => Ok(to_typst(&dnode)),
        ExportFormat::Markdown => Ok(format!("$$\n{}\n$$\n", to_latex(&dnode))),
        ExportFormat::HtmlMathMl => {
            let mml = to_mathml(&dnode);
            Ok(wrap_html_doc(
                "MathRix Export",
                &format!("<section class=\"expr\">{mml}</section>"),
            ))
        }
        ExportFormat::Svg => Ok(to_svg(&dnode, 24.0, "#0F172A", "#334155")),
        ExportFormat::Csv => export_expression_csv(code),
        ExportFormat::Json => {
            let payload = ExprJsonExport {
                schema_version: "1.0",
                input: code.trim().to_owned(),
                latex: to_latex(&dnode),
                typst: to_typst(&dnode),
                mathml: to_mathml(&dnode),
            };
            serde_json::to_string_pretty(&payload)
                .map_err(|e| ExportError::Serialize(e.to_string()))
        }
        ExportFormat::Obj => export_surface_obj(code, &SurfaceGridConfig::default()),
        ExportFormat::Stl => export_surface_stl(code, &SurfaceGridConfig::default()),
        ExportFormat::Png | ExportFormat::Pdf | ExportFormat::Mathrixz => {
            Err(ExportError::Serialize(format!(
                "format `.{}` is binary; use `export_expression_bytes`",
                format.extension()
            )))
        }
    }
}

/// Exports a single MathRix expression string into raw bytes for **any** supported [`ExportFormat`]
/// (including binary PNG, Vector PDF 1.4, and 3D OBJ/STL meshes).
pub fn export_expression_bytes(code: &str, format: ExportFormat) -> Result<Vec<u8>, ExportError> {
    match format {
        ExportFormat::Png => export_expr_png(code, 28.0, 2.5),
        ExportFormat::Pdf => export_expr_pdf(code, 26.0),
        ExportFormat::Obj => {
            export_surface_obj(code, &SurfaceGridConfig::default()).map(String::into_bytes)
        }
        ExportFormat::Stl => {
            export_surface_stl(code, &SurfaceGridConfig::default()).map(String::into_bytes)
        }
        ExportFormat::Mathrixz => {
            let mut doc = WorksheetDoc {
                title: "MathRix Export".to_owned(),
                ..WorksheetDoc::default()
            };
            doc.cells.push(mathrix_proto::WorksheetCellDto {
                id: "c1".to_owned(),
                kind: CellKindDto::Math,
                input_code: code.trim().to_owned(),
                ..mathrix_proto::WorksheetCellDto::default()
            });
            export_mathrixz(&doc)
        }
        _ => export_expression(code, format).map(String::into_bytes),
    }
}

fn export_expression_csv(code: &str) -> Result<String, ExportError> {
    let parsed = parse(code.trim(), &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Err(ExportError::Parse(
            "invalid expression for CSV sampling".to_owned(),
        ));
    }
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx)
        .map_err(|e| ExportError::Lower(e.to_string()))?;
    let var_sym = syms.intern("x");
    let prog = Program::compile(&arena, &syms, id, &[var_sym])
        .map_err(|e| ExportError::Sample(e.to_string()))?;

    let n = 101usize;
    let xs: Vec<f64> = (0..n)
        .map(|i| -10.0 + 20.0 * (i as f64) / ((n - 1) as f64))
        .collect();
    let mut ys = vec![0.0_f64; n];
    prog.eval_batch_1d(&xs, &mut ys);

    let mut out = String::from("x,y\n");
    for (x, y) in xs.into_iter().zip(ys) {
        if y.is_finite() {
            let _ = writeln!(out, "{x:.6},{y:.12}");
        } else {
            let _ = writeln!(out, "{x:.6},");
        }
    }
    Ok(out)
}

/// Exports a full `.mathrix` [`WorksheetDoc`] to the requested deterministic [`ExportFormat`].
pub fn export_worksheet(doc: &WorksheetDoc, format: ExportFormat) -> Result<String, ExportError> {
    match format {
        ExportFormat::Json => {
            serde_json::to_string_pretty(doc).map_err(|e| ExportError::Serialize(e.to_string()))
        }
        ExportFormat::Markdown => {
            let mut out = format!("# {}\n\n", doc.title);
            for (idx, cell) in doc.cells.iter().enumerate() {
                if cell.kind == CellKindDto::Note {
                    let note = cell.note_markdown.as_deref().unwrap_or(&cell.input_code);
                    let _ = writeln!(out, "{note}\n");
                    continue;
                }
                let in_tex = parse_to_dnode(&cell.input_code)
                    .map_or_else(|_| cell.input_code.clone(), |d| to_latex(&d));
                let _ = writeln!(out, "### Cell {}\n\n$$\n{in_tex}\n$$\n", idx + 1);
                if let Some(cache) = &cell.cache {
                    if let Some(exact) = &cache.exact_code {
                        let ex_tex =
                            parse_to_dnode(exact).map_or_else(|_| exact.clone(), |d| to_latex(&d));
                        let _ = writeln!(out, "$$\n= {ex_tex}\n$$\n");
                    }
                    if let Some(dec) = &cache.decimal_guaranteed {
                        let _ = writeln!(out, "> `≈ {dec}`\n");
                    }
                }
            }
            Ok(out)
        }
        ExportFormat::Latex => {
            let mut out = format!("\\section*{{{}}}\n\n", doc.title);
            for cell in &doc.cells {
                if cell.kind == CellKindDto::Note {
                    let note = cell.note_markdown.as_deref().unwrap_or(&cell.input_code);
                    let _ = writeln!(out, "{note}\n");
                    continue;
                }
                let in_tex = parse_to_dnode(&cell.input_code)
                    .map_or_else(|_| cell.input_code.clone(), |d| to_latex(&d));
                if let Some(exact) = cell.cache.as_ref().and_then(|c| c.exact_code.as_deref()) {
                    let ex_tex =
                        parse_to_dnode(exact).map_or_else(|_| exact.to_owned(), |d| to_latex(&d));
                    let _ = writeln!(out, "\\[{in_tex} = {ex_tex}\\]\n");
                } else {
                    let _ = writeln!(out, "\\[{in_tex}\\]\n");
                }
            }
            Ok(out)
        }
        ExportFormat::Typst => {
            let mut out = format!("= {}\n\n", doc.title);
            for cell in &doc.cells {
                if cell.kind == CellKindDto::Note {
                    let note = cell.note_markdown.as_deref().unwrap_or(&cell.input_code);
                    let _ = writeln!(out, "{note}\n");
                    continue;
                }
                let in_typ = parse_to_dnode(&cell.input_code)
                    .map_or_else(|_| cell.input_code.clone(), |d| to_typst(&d));
                if let Some(exact) = cell.cache.as_ref().and_then(|c| c.exact_code.as_deref()) {
                    let ex_typ =
                        parse_to_dnode(exact).map_or_else(|_| exact.to_owned(), |d| to_typst(&d));
                    let _ = writeln!(out, "$ {in_typ} = {ex_typ} $\n");
                } else {
                    let _ = writeln!(out, "$ {in_typ} $\n");
                }
            }
            Ok(out)
        }
        ExportFormat::HtmlMathMl => {
            let mut body = format!("<h1>{}</h1>\n", escape_xml(&doc.title));
            for (idx, cell) in doc.cells.iter().enumerate() {
                if cell.kind == CellKindDto::Note {
                    let note = cell.note_markdown.as_deref().unwrap_or(&cell.input_code);
                    let _ = writeln!(body, "<p class=\"note\">{}</p>", escape_xml(note));
                    continue;
                }
                let in_mml = parse_to_dnode(&cell.input_code).map_or_else(
                    |_| format!("<code>{}</code>", escape_xml(&cell.input_code)),
                    |d| to_mathml(&d),
                );
                let _ = writeln!(
                    body,
                    "<article class=\"cell\"><div class=\"meta\">#{}</div>{in_mml}",
                    idx + 1
                );
                if let Some(cache) = &cell.cache {
                    if let Some(exact) = &cache.exact_code {
                        let ex_mml = parse_to_dnode(exact).map_or_else(
                            |_| format!("<code>{}</code>", escape_xml(exact)),
                            |d| to_mathml(&d),
                        );
                        let _ = writeln!(body, "<div class=\"result\">{ex_mml}</div>");
                    }
                    if let Some(dec) = &cache.decimal_guaranteed {
                        let _ = writeln!(body, "<div class=\"approx\">≈ {}</div>", escape_xml(dec));
                    }
                }
                body.push_str("</article>\n");
            }
            Ok(wrap_html_doc(&doc.title, &body))
        }
        ExportFormat::Svg => {
            if let Some(first_code) = doc
                .cells
                .iter()
                .find(|c| c.kind == CellKindDto::Math && !c.input_code.trim().is_empty())
                .map(|c| c.input_code.as_str())
            {
                export_expression(first_code, ExportFormat::Svg)
            } else {
                Ok(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"></svg>"#
                        .to_owned(),
                )
            }
        }
        ExportFormat::Csv => {
            let mut out = String::from("id,kind,input,exact,decimal\n");
            for cell in &doc.cells {
                let (kind, input_text) = match cell.kind {
                    CellKindDto::Math => ("math", cell.input_code.as_str()),
                    CellKindDto::Note => (
                        "note",
                        cell.note_markdown
                            .as_deref()
                            .unwrap_or(cell.input_code.as_str()),
                    ),
                };
                let exact = cell
                    .cache
                    .as_ref()
                    .and_then(|c| c.exact_code.as_deref())
                    .unwrap_or("");
                let dec = cell
                    .cache
                    .as_ref()
                    .and_then(|c| c.decimal_guaranteed.as_deref())
                    .unwrap_or("");
                let _ = writeln!(
                    out,
                    "{},{},{},{},{}",
                    csv_escape(&cell.id),
                    kind,
                    csv_escape(input_text),
                    csv_escape(exact),
                    csv_escape(dec)
                );
            }
            Ok(out)
        }
        ExportFormat::Obj => {
            if let Some(first_code) = doc
                .cells
                .iter()
                .find(|c| c.kind == CellKindDto::Math && !c.input_code.trim().is_empty())
                .map(|c| c.input_code.as_str())
            {
                export_surface_obj(first_code, &SurfaceGridConfig::default())
            } else {
                Err(ExportError::Sample(
                    "worksheet contains no math cell for 3D OBJ export".to_owned(),
                ))
            }
        }
        ExportFormat::Stl => {
            if let Some(first_code) = doc
                .cells
                .iter()
                .find(|c| c.kind == CellKindDto::Math && !c.input_code.trim().is_empty())
                .map(|c| c.input_code.as_str())
            {
                export_surface_stl(first_code, &SurfaceGridConfig::default())
            } else {
                Err(ExportError::Sample(
                    "worksheet contains no math cell for 3D STL export".to_owned(),
                ))
            }
        }
        ExportFormat::Png | ExportFormat::Pdf | ExportFormat::Mathrixz => {
            Err(ExportError::Serialize(format!(
                "format `.{}` is binary; use `export_worksheet_bytes`",
                format.extension()
            )))
        }
    }
}

/// Exports a full `.mathrix` [`WorksheetDoc`] into raw bytes for **any** supported
/// [`ExportFormat`] (including binary PNG, Vector PDF 1.4, and compressed `*.mathrixz`).
pub fn export_worksheet_bytes(
    doc: &WorksheetDoc,
    format: ExportFormat,
) -> Result<Vec<u8>, ExportError> {
    match format {
        ExportFormat::Png => export_worksheet_png(doc),
        ExportFormat::Pdf => export_worksheet_pdf(doc),
        ExportFormat::Mathrixz => export_mathrixz(doc),
        _ => export_worksheet(doc, format).map(String::into_bytes),
    }
}

fn wrap_html_doc(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n\
         <style>body{{font-family:system-ui,sans-serif;max-width:780px;margin:2rem auto;padding:0 1.25rem;color:#0F172A;background:#FFFFFF;}}\
         .cell{{border:1px solid #E2E8F0;border-radius:12px;padding:1rem 1.25rem;margin-bottom:1rem;}}\
         .meta{{font-size:.75rem;color:#475569;margin-bottom:.5rem;}}\
         .result{{border-top:1px solid #E2E8F0;margin-top:.75rem;padding-top:.75rem;font-size:1.25rem;}}\
         .approx{{font-size:.9rem;color:#475569;margin-top:.35rem;}}</style>\n</head>\n<body>\n{body}\n</body>\n</html>\n",
        escape_xml(title)
    )
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use mathrix_proto::{CellCacheDto, WorksheetCellDto};

    use super::*;

    #[test]
    fn limit_and_list_export_to_latex_typst_mathml_and_svg() {
        let tex = export_expression("limit(sin(x)/x, x, 0)", ExportFormat::Latex).unwrap();
        assert!(tex.contains(r"\lim_{x \to 0}"), "unexpected LaTeX: {tex}");

        let tex_r = export_expression(r#"limit(1/x, x, 0, "+")"#, ExportFormat::Latex).unwrap();
        assert!(
            tex_r.contains(r"\lim_{x \to 0^+}"),
            "unexpected one-sided LaTeX: {tex_r}"
        );

        let typ = export_expression(r#"limit(1/x, x, 0, "-")"#, ExportFormat::Typst).unwrap();
        assert!(typ.contains("lim_(x -> 0^-)"), "unexpected Typst: {typ}");

        let ml = export_expression("limit(sin(x)/x, x, 0)", ExportFormat::HtmlMathMl).unwrap();
        assert!(
            ml.contains("<munder><mo>lim</mo>"),
            "unexpected MathML: {ml}"
        );

        let svg = export_expression("limit(sin(x)/x, x, 0)", ExportFormat::Svg).unwrap();
        assert!(
            svg.contains("<svg") && svg.contains("lim"),
            "unexpected SVG: {svg}"
        );

        let list_typ = export_expression("list(1, 2, 3, 6)", ExportFormat::Typst).unwrap();
        assert_eq!(list_typ, "[1, 2, 3, 6]");

        let int_tex = export_expression("integrate(x^2, x)", ExportFormat::Latex).unwrap();
        assert!(
            int_tex.contains(r"\int") && int_tex.contains("dx"),
            "unexpected LaTeX: {int_tex}"
        );

        let def_tex =
            export_expression("integrate(sin(x), x, 0, pi)", ExportFormat::Latex).unwrap();
        assert!(
            def_tex.contains(r"\int_{0}^{\pi}"),
            "unexpected def LaTeX: {def_tex}"
        );

        let def_typ =
            export_expression("integrate(sin(x), x, 0, pi)", ExportFormat::Typst).unwrap();
        assert!(
            def_typ.contains("integral_(0)^(pi)") && def_typ.contains("dif x"),
            "unexpected Typst: {def_typ}"
        );

        let def_ml =
            export_expression("integrate(sin(x), x, 0, pi)", ExportFormat::HtmlMathMl).unwrap();
        assert!(
            def_ml.contains("<msubsup><mo>∫</mo>"),
            "unexpected MathML: {def_ml}"
        );

        let def_svg = export_expression("integrate(sin(x), x, 0, pi)", ExportFormat::Svg).unwrap();
        assert!(
            def_svg.contains("<svg") && def_svg.contains("<path"),
            "unexpected SVG: {def_svg}"
        );
    }

    #[test]
    fn expression_exports_across_all_seven_formats() {
        let expr = "(sqrt(2) + sqrt(6)) / 4";
        let tex = export_expression(expr, ExportFormat::Latex).unwrap();
        assert!(tex.contains(r"\frac") && tex.contains(r"\sqrt"));

        let typ = export_expression(expr, ExportFormat::Typst).unwrap();
        assert!(typ.contains("frac(") && typ.contains("sqrt(2)") && typ.contains("sqrt(6)"));

        let md = export_expression(expr, ExportFormat::Markdown).unwrap();
        assert!(md.starts_with("$$\n") && md.contains(r"\frac"));

        let html = export_expression(expr, ExportFormat::HtmlMathMl).unwrap();
        assert!(html.contains("<math ") && html.contains("<mfrac>") && html.contains("<msqrt>"));

        let svg = export_expression(expr, ExportFormat::Svg).unwrap();
        assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"));

        let json = export_expression(expr, ExportFormat::Json).unwrap();
        let val: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(val["schema_version"], "1.0");
        assert!(val["typst"].as_str().unwrap().contains("frac("));

        let csv = export_expression("x^2 - 1", ExportFormat::Csv).unwrap();
        assert!(csv.starts_with("x,y\n"));
        assert!(csv.lines().count() > 50);

        // Combinatorics Typst + LaTeX fidelity
        let comb_typ = export_expression("comb(n, k)", ExportFormat::Typst).unwrap();
        assert_eq!(comb_typ, "binom(n, k)");
        let comb_tex = export_expression("comb(n, k)", ExportFormat::Latex).unwrap();
        assert_eq!(comb_tex, r"\binom{n}{k}");
    }

    #[test]
    fn worksheet_exports_to_markdown_html_mathml_latex_typst_csv_and_json() {
        let mut doc = WorksheetDoc {
            title: "Sprint 5B Test".to_owned(),
            ..WorksheetDoc::default()
        };
        doc.cells.push(WorksheetCellDto {
            id: "c1".to_owned(),
            kind: CellKindDto::Math,
            input_code: "sqrt(8) + 2".to_owned(),
            cache: Some(CellCacheDto {
                exact_code: Some("2 + 2*sqrt(2)".to_owned()),
                decimal_guaranteed: Some("4.8284271247461900976".to_owned()),
                ..CellCacheDto::default()
            }),
            ..WorksheetCellDto::default()
        });

        let md = export_worksheet(&doc, ExportFormat::Markdown).unwrap();
        assert!(md.contains("# Sprint 5B Test") && md.contains("$$") && md.contains("4.828427"));

        let html = export_worksheet(&doc, ExportFormat::HtmlMathMl).unwrap();
        assert!(html.contains("<math ") && html.contains("Sprint 5B Test"));

        let typ = export_worksheet(&doc, ExportFormat::Typst).unwrap();
        assert!(typ.contains("= Sprint 5B Test") && typ.contains("sqrt(8)"));

        let csv = export_worksheet(&doc, ExportFormat::Csv).unwrap();
        assert!(csv.starts_with("id,kind,input,exact,decimal\n") && csv.contains("sqrt(8) + 2"));

        let json = export_worksheet(&doc, ExportFormat::Json).unwrap();
        assert!(json.contains("Sprint 5B Test"));
    }

    #[test]
    fn sprint11_png_pdf_obj_stl_and_mathrixz_exporters_work_cleanly() {
        let expr = "integrate(1/(1+x^2), x, 0, inf) = pi/2";
        let png = export_expr_png(expr, 28.0, 2.5).expect("PNG export");
        assert!(
            png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            "PNG magic signature must be valid"
        );
        assert!(
            png.len() > 512,
            "rendered PNG must contain non-trivial pixels"
        );

        let pdf = export_expr_pdf(expr, 26.0).expect("PDF export");
        assert!(pdf.starts_with(b"%PDF-1.4\n"), "PDF 1.4 header required");
        assert!(
            pdf.windows(b"%%EOF".len()).any(|w| w == b"%%EOF"),
            "PDF trailer %%EOF required"
        );

        let obj = export_surface_obj("sin(x)*cos(y)", &SurfaceGridConfig::default())
            .expect("3D OBJ export");
        assert!(obj.contains("\nv ") && obj.contains("\nf "));

        let stl_ascii = export_surface_stl("sin(x)*cos(y)", &SurfaceGridConfig::default())
            .expect("3D ASCII STL export");
        assert!(
            stl_ascii.starts_with("solid mathrix_surface\n")
                && stl_ascii.contains("facet normal ")
                && stl_ascii.contains("endsolid mathrix_surface\n")
        );

        let stl_bin = export_surface_stl_binary("x^2 + y^2", &SurfaceGridConfig::default())
            .expect("3D binary STL export");
        assert!(stl_bin.len() > 84);
        let tri_count = u32::from_le_bytes([stl_bin[80], stl_bin[81], stl_bin[82], stl_bin[83]]);
        assert_eq!(stl_bin.len(), 84 + (tri_count as usize) * 50);

        let mut doc = WorksheetDoc {
            title: "Sprint 11 Archive Test".to_owned(),
            ..WorksheetDoc::default()
        };
        doc.cells.push(WorksheetCellDto {
            id: "c1".to_owned(),
            kind: CellKindDto::Math,
            input_code: "sqrt((x^2+1)/(x-1))".to_owned(),
            cache: Some(CellCacheDto {
                exact_code: Some("sqrt((x^2+1)/(x-1))".to_owned()),
                ..CellCacheDto::default()
            }),
            ..WorksheetCellDto::default()
        });
        let ws_png = export_worksheet_bytes(&doc, ExportFormat::Png).expect("worksheet PNG");
        assert!(ws_png.starts_with(&[0x89, b'P', b'N', b'G']));
        let ws_pdf = export_worksheet_bytes(&doc, ExportFormat::Pdf).expect("worksheet PDF");
        assert!(ws_pdf.starts_with(b"%PDF-1.4\n"));

        let archive = export_mathrixz(&doc).expect("export mathrixz");
        assert!(archive.starts_with(&[0x1F, 0x8B]), "gzip header required");
        let restored = import_mathrixz(&archive).expect("import mathrixz");
        assert_eq!(restored.title, doc.title);
        assert_eq!(restored.cells.len(), 1);
        assert_eq!(restored.cells[0].input_code, "sqrt((x^2+1)/(x-1))");
    }

    #[test]
    fn generates_stix_two_math_visual_preview_pngs() {
        let previews = [
            (
                "stix_preview_1_integral.png",
                "integrate(1/(1+x^2), x, 0, inf) = pi/2",
            ),
            ("stix_preview_2_radical.png", "sqrt((x^2+1)/(x-1))"),
            ("stix_preview_3_matrix.png", "[[1, 2], [3, 4]]"),
            ("stix_preview_4_limit.png", "limit((1+1/x)^x, x, inf) = e"),
        ];
        let out_dir =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug");
        let _ = std::fs::create_dir_all(&out_dir);

        for (file_name, expr) in previews {
            let png = export_expr_png(expr, 32.0, 3.0)
                .unwrap_or_else(|e| panic!("failed to render `{expr}`: {e}"));
            assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
            assert!(png.len() > 600, "preview `{file_name}` unexpectedly small");
            let dest = out_dir.join(file_name);
            std::fs::write(&dest, &png)
                .unwrap_or_else(|e| panic!("failed writing {}: {e}", dest.display()));
        }
    }

    #[test]
    fn audit_surface_obj_supports_z_eq_extra_funcs_and_sanitizes_newlines() {
        let cfg = SurfaceGridConfig {
            nx: 6,
            ny: 6,
            ..SurfaceGridConfig::default()
        };
        let obj_eq = export_surface_obj("z = x^2 - y^2", &cfg).expect("z = f(x,y) form");
        assert!(obj_eq.contains("\nv ") && obj_eq.contains("\nf "));

        let obj_log_cot = export_surface_obj("log(2, x^2 + y^2 + 2) + floor(x)", &cfg)
            .expect("log_base and floor in 3D surface");
        assert!(obj_log_cot.contains("\nv ") && obj_log_cot.contains("\nf "));

        // Newlines inside the expression must never split out of the `# z = ...` comment line.
        let obj_nl = export_surface_obj("x^2 +\n y^2", &cfg).expect("multiline expr");
        let header_lines: Vec<&str> = obj_nl.lines().take(3).collect();
        assert!(header_lines[0].starts_with("# "));
        assert!(header_lines[1].starts_with("# z = "));
        assert_eq!(header_lines[2], "o mathrix_surface");
    }

    #[test]
    fn audit_import_mathrixz_validates_schema_and_sanitizes_untrusted_caches() {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use std::io::Write;

        let gzip = |s: &str| {
            let mut enc = GzEncoder::new(Vec::new(), Compression::default());
            enc.write_all(s.as_bytes()).unwrap();
            enc.finish().unwrap()
        };

        // Invalid format discriminator must be rejected.
        let bad_fmt = gzip(r#"{"format":"evil-doc","format_version":"1.0","cells":[]}"#);
        assert!(import_mathrixz(&bad_fmt).is_err());

        // Malformed format_version must be rejected.
        let bad_ver =
            gzip(r#"{"format":"mathrix-worksheet","format_version":"not-semver","cells":[]}"#);
        assert!(import_mathrixz(&bad_ver).is_err());

        // Forged cache with mismatched input_hash must be stripped, while valid hashed cache survives.
        let mut doc = WorksheetDoc {
            title: "Cache Audit".to_owned(),
            ..WorksheetDoc::default()
        };
        doc.cells.push(WorksheetCellDto {
            id: "c_forged".to_owned(),
            kind: CellKindDto::Math,
            input_code: "2 + 2".to_owned(),
            cache: Some(CellCacheDto {
                build_id: "b1".to_owned(),
                input_hash: "fnv1a64:0000000000000000".to_owned(),
                exact_code: Some("5".to_owned()),
                ..CellCacheDto::default()
            }),
            ..WorksheetCellDto::default()
        });
        doc.cells.push(WorksheetCellDto {
            id: "c_valid".to_owned(),
            kind: CellKindDto::Math,
            input_code: "3 + 3".to_owned(),
            cache: Some(CellCacheDto {
                build_id: "b1".to_owned(),
                input_hash: mathrix_proto::hash_cell_input("3 + 3"),
                exact_code: Some("6".to_owned()),
                ..CellCacheDto::default()
            }),
            ..WorksheetCellDto::default()
        });
        let bytes = export_mathrixz(&doc).unwrap();
        let restored = import_mathrixz(&bytes).unwrap();
        assert!(
            restored.cells[0].cache.is_none(),
            "forged cache must be stripped on .mathrixz import"
        );
        assert_eq!(
            restored.cells[1]
                .cache
                .as_ref()
                .and_then(|c| c.exact_code.as_deref()),
            Some("6")
        );
    }

    #[test]
    fn audit_worksheet_png_and_pdf_render_notes_scale_wide_math_and_support_tall_sheets() {
        let mut note_only = WorksheetDoc {
            title: "Note Only".to_owned(),
            ..WorksheetDoc::default()
        };
        note_only.cells.push(WorksheetCellDto {
            id: "n1".to_owned(),
            kind: CellKindDto::Note,
            note_markdown: Some(
                "Theorem: For every real x, x^2 + 1 is strictly positive and never vanishes on R."
                    .to_owned(),
            ),
            ..WorksheetCellDto::default()
        });
        let empty = WorksheetDoc::default();
        let png_note = export_worksheet_png(&note_only).unwrap();
        let png_empty = export_worksheet_png(&empty).unwrap();
        assert_ne!(
            png_note, png_empty,
            "Note cells must render in worksheet PNG"
        );

        let pdf_note = export_worksheet_pdf(&note_only).unwrap();
        let pdf_empty = export_worksheet_pdf(&empty).unwrap();
        assert!(pdf_note.starts_with(b"%PDF-1.4\n"));
        assert_ne!(
            pdf_note, pdf_empty,
            "Note cells must render in worksheet PDF"
        );

        // Wide expression + tall multi-cell sheet must succeed cleanly without clamping at 4096 px height.
        let mut tall = WorksheetDoc {
            title: "Tall Sheet".to_owned(),
            ..WorksheetDoc::default()
        };
        tall.cells.push(WorksheetCellDto {
            id: "wide".to_owned(),
            kind: CellKindDto::Math,
            input_code:
                "a_1 + a_2 + a_3 + a_4 + a_5 + a_6 + a_7 + a_8 + a_9 + a_10 + a_11 + a_12 + a_13 + a_14 + a_15"
                    .to_owned(),
            ..WorksheetCellDto::default()
        });
        for i in 0..85 {
            tall.cells.push(WorksheetCellDto {
                id: format!("c{i}"),
                kind: CellKindDto::Math,
                input_code: format!("(x + {i})^2 / (x^2 + 1)"),
                ..WorksheetCellDto::default()
            });
        }
        let tall_png = export_worksheet_png(&tall).unwrap();
        // PNG IHDR chunk starts at byte 16: width (u32 BE), height (u32 BE).
        let px_h = u32::from_be_bytes([tall_png[20], tall_png[21], tall_png[22], tall_png[23]]);
        assert!(
            px_h > 4096 && px_h <= 8192,
            "tall worksheet PNG height should exceed old 4096px cap, got {px_h}"
        );
        let tall_pdf = export_worksheet_pdf(&tall).unwrap();
        assert!(tall_pdf.starts_with(b"%PDF-1.4\n"));
        assert!(tall_pdf.windows(b"%%EOF".len()).any(|w| w == b"%%EOF"));
    }
}
