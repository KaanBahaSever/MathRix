#![forbid(unsafe_code)]

//! Linear mathematical syntax: never-panicking Pratt parser and code/LaTeX/Unicode printers.
//!
//! Sprint 1 provides [`SourceText`], [`parse`] (`DecimalMark::Dot | Comma`), and printers
//! (`print_code`, `print_latex`, `print_unicode`). The 2D visual `EditTree` will extend this
//! crate in Sprint 4–6 without changing the code-mode contract.

pub mod lexer;
pub mod parser;
pub mod printer;

pub use lexer::{DecimalMark, ParseConfig};
pub use parser::{Diagnostic, DiagnosticSeverity, ParseOutput, parse};
pub use printer::{NumberFormat, format_decimal_str, print_code, print_latex, print_unicode};

/// Sprint 1 source document container (linear code text).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceText {
    /// Raw UTF-8 input text preserved untouched.
    pub text: String,
}

impl SourceText {
    /// Creates a new [`SourceText`] from a string.
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }
}

#[cfg(test)]
mod tests {
    use mathrix_ir::{
        AngleMode, Arena, DisplayOptions, EvalContext, SymbolTable, lower, to_display,
    };
    use proptest::prelude::*;

    use super::*;

    fn parse_dot(s: &str) -> ParseOutput {
        parse(s, &ParseConfig::default())
    }

    #[test]
    fn precedence_unary_minus_and_power() {
        // `-x^2` must parse as `-(x^2)` and `2^-1` as `2^(-1)`.
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();

        let p1 = parse_dot("-x^2");
        assert!(p1.diagnostics.is_empty());
        let id1 = lower(&p1.ast, &mut arena, &mut syms, &ctx).unwrap();
        assert_eq!(
            print_code(&to_display(&arena, &syms, id1, &DisplayOptions::default())),
            "-x^2"
        );

        let p2 = parse_dot("2^-1");
        assert!(p2.diagnostics.is_empty());
        let id2 = lower(&p2.ast, &mut arena, &mut syms, &ctx).unwrap();
        assert_eq!(
            print_code(&to_display(&arena, &syms, id2, &DisplayOptions::default())),
            "1/2"
        );
    }

    #[test]
    fn ambiguous_implicit_mul_after_div_emits_warning() {
        let out = parse_dot("1/2x");
        assert!(
            out.diagnostics
                .iter()
                .any(|d| d.code == "AmbiguousImplicitMul"
                    && d.severity == DiagnosticSeverity::Warning),
            "expected AmbiguousImplicitMul warning, got {:?}",
            out.diagnostics
        );
        assert!(!out.ast.has_errors());
    }

    #[test]
    fn whitespace_separated_identifiers_are_syntax_error_with_hint() {
        let out = parse_dot("x y");
        assert!(out.ast.has_errors());
        assert!(
            out.diagnostics.iter().any(|d| d.message.contains('*')),
            "expected multiplication hint, got {:?}",
            out.diagnostics
        );
    }

    #[test]
    fn comma_decimal_mode_uses_semicolon_arg_separator() {
        let cfg = ParseConfig {
            decimal: DecimalMark::Comma,
        };
        let out = parse("log(10; 1,5)", &cfg);
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);

        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let id = lower(&out.ast, &mut arena, &mut syms, &EvalContext::default()).unwrap();
        let code = print_code(&to_display(&arena, &syms, id, &DisplayOptions::default()));
        assert_eq!(code, "log(10, 3/2)");
    }

    #[test]
    fn degree_and_trig_no_double_scaling() {
        let out_explicit = parse_dot("sin(30°)");
        let out_bare = parse_dot("sin(30)");
        let mut syms = SymbolTable::new();
        let mut a1 = Arena::default();
        let mut a2 = Arena::default();
        let deg_ctx = EvalContext {
            angle: AngleMode::Degree,
            ..EvalContext::default()
        };
        let id_explicit = lower(&out_explicit.ast, &mut a1, &mut syms, &deg_ctx).unwrap();
        let id_bare = lower(&out_bare.ast, &mut a2, &mut syms, &deg_ctx).unwrap();
        let imported = a1.import(&a2, id_bare).unwrap();
        assert_eq!(id_explicit, imported);
    }

    #[test]
    fn log_is_base10_and_ln_is_natural() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let ctx = EvalContext::default();

        let id_log = lower(&parse_dot("log(100)").ast, &mut arena, &mut syms, &ctx).unwrap();
        let id_ln = lower(&parse_dot("ln(e)").ast, &mut arena, &mut syms, &ctx).unwrap();
        let id_log2 = lower(&parse_dot("log(2, 8)").ast, &mut arena, &mut syms, &ctx).unwrap();

        assert_eq!(
            print_code(&to_display(
                &arena,
                &syms,
                id_log,
                &DisplayOptions::default()
            )),
            "log(100)"
        );
        assert_eq!(
            print_code(&to_display(
                &arena,
                &syms,
                id_ln,
                &DisplayOptions::default()
            )),
            "ln(e)"
        );
        assert_eq!(
            print_code(&to_display(
                &arena,
                &syms,
                id_log2,
                &DisplayOptions::default()
            )),
            "log(2, 8)"
        );
    }

    #[test]
    fn unicode_and_latex_printers() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let ctx = EvalContext::default();
        let id = lower(&parse_dot("2 + 2*sqrt(2)").ast, &mut arena, &mut syms, &ctx).unwrap();
        let d = to_display(&arena, &syms, id, &DisplayOptions::default());
        assert_eq!(print_code(&d), "2 + 2*sqrt(2)");
        assert_eq!(print_latex(&d), "2 + 2\\sqrt{2}");
        assert_eq!(print_unicode(&d, &NumberFormat::default()), "2 + 2√2");
    }

    #[test]
    fn malformed_inputs_never_panic() {
        let bad = [
            "",
            "   ",
            "(",
            ")",
            "()",
            "(((",
            ")))",
            "+",
            "-",
            "*",
            "/",
            "^",
            "2 +",
            "+ * /",
            "sin(",
            "sin(,)",
            "1..2",
            "1,,2",
            "1 = 2 = 3",
            "√",
            "x^",
            "2e+",
            "@#$%",
            "a + (b *",
        ];
        for s in bad {
            let out_dot = parse(
                s,
                &ParseConfig {
                    decimal: DecimalMark::Dot,
                },
            );
            let out_comma = parse(
                s,
                &ParseConfig {
                    decimal: DecimalMark::Comma,
                },
            );
            assert!(!out_dot.ast.nodes.is_empty());
            assert!(!out_comma.ast.nodes.is_empty());
        }
    }

    proptest! {
        /// Parser must never panic on arbitrary UTF-8 input.
        #[test]
        fn parser_never_panics_on_arbitrary_strings(s in "\\PC{0,64}") {
            let out = parse(&s, &ParseConfig::default());
            prop_assert!(!out.ast.nodes.is_empty());
        }

        /// `parse(print_code(to_display(e)))` round-trips cleanly and `print_code` is idempotent.
        #[test]
        fn parse_print_code_roundtrip(
            a in -20i64..=20,
            b in -20i64..=20,
            c in 1i64..=9,
            d in 1i64..=5,
        ) {
            let src = format!("({a}*x^{d} + {b}) / {c} + sqrt({c})");
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext::default();

            let p1 = parse_dot(&src);
            prop_assert!(p1.diagnostics.is_empty());
            let id1 = lower(&p1.ast, &mut arena, &mut syms, &ctx).unwrap();
            let code1 = print_code(&to_display(&arena, &syms, id1, &DisplayOptions::default()));

            let p2 = parse_dot(&code1);
            prop_assert!(p2.diagnostics.is_empty(), "failed reparsing `{code1}`: {:?}", p2.diagnostics);
            let id2 = lower(&p2.ast, &mut arena, &mut syms, &ctx).unwrap();
            let code2 = print_code(&to_display(&arena, &syms, id2, &DisplayOptions::default()));

            prop_assert_eq!(code1, code2);
        }
    }

    #[test]
    fn adversarial_precedence_unicode_and_comma_decimal() {
        let eval_code = |src: &str, cfg: ParseConfig, angle: AngleMode| -> String {
            let p = parse(src, &cfg);
            assert!(
                !p.ast.has_errors(),
                "parse failed for `{src}`: {:?}",
                p.diagnostics
            );
            let mut arena = Arena::default();
            let mut syms = SymbolTable::new();
            let ctx = EvalContext {
                angle,
                ..EvalContext::default()
            };
            let id = lower(&p.ast, &mut arena, &mut syms, &ctx).unwrap();
            print_code(&to_display(&arena, &syms, id, &DisplayOptions::default()))
        };

        let dot = ParseConfig::default();
        let comma = ParseConfig {
            decimal: DecimalMark::Comma,
        };

        // Right-associative power & unary precedence.
        assert_eq!(eval_code("-x^2", dot, AngleMode::Radian), "-x^2");
        assert_eq!(eval_code("2^3^2", dot, AngleMode::Radian), "2^(3^2)");
        assert_eq!(eval_code("-2^2", dot, AngleMode::Radian), "-2^2");
        assert_eq!(eval_code("(-2)^2", dot, AngleMode::Radian), "(-2)^2");
        assert_eq!(eval_code("2^-3", dot, AngleMode::Radian), "1/2^3");
        assert_eq!(eval_code("1/2*x", dot, AngleMode::Radian), "1*x/2");
        assert_eq!(eval_code("1/2x", dot, AngleMode::Radian), "1*x/2");
        assert_eq!(eval_code("--x", dot, AngleMode::Radian), "x");
        assert_eq!(eval_code("+x", dot, AngleMode::Radian), "x");

        // Unicode operators, Greek letters, and superscripts `²`, `³`, `⁻²`.
        assert_eq!(
            eval_code("x² + 2×x − 3÷2", dot, AngleMode::Radian),
            "x^2 + 2*x - 3/2"
        );
        assert_eq!(eval_code("-x²", dot, AngleMode::Radian), "-x^2");
        assert_eq!(eval_code("x³ + x⁻²", dot, AngleMode::Radian), "x^3 + 1/x^2");
        assert_eq!(
            eval_code("r = 1 + cos(θ)", dot, AngleMode::Radian),
            "r = 1 + cos(θ)"
        );
        assert_eq!(eval_code("2π", dot, AngleMode::Radian), "2*pi");

        // Comma decimal mode (`1,5 + 2,5`, `max(1,5; 2,5)`).
        assert_eq!(
            eval_code("1,5 + 2,5", comma, AngleMode::Radian),
            "3/2 + 5/2"
        );
        assert_eq!(
            eval_code("max(1,5; 2,5)", comma, AngleMode::Radian),
            "max(3/2, 5/2)"
        );

        // `sin(30° + 60°)` lowers identically in both Radian and Degree modes (no double-scaling!).
        let s_rad = eval_code("sin(30° + 60°)", dot, AngleMode::Radian);
        let s_deg = eval_code("sin(30° + 60°)", dot, AngleMode::Degree);
        assert_eq!(s_rad, s_deg);
    }

    #[test]
    fn adversarial_deep_nesting_and_unclosed_delimiters_never_overflow() {
        let dot = ParseConfig::default();

        // 2000 nested parentheses must hit RecursionLimit gracefully without stack overflow.
        let deep_parens = format!("{}1{}", "(".repeat(2000), ")".repeat(2000));
        let out_p = parse(&deep_parens, &dot);
        assert!(out_p.ast.has_errors());
        assert!(out_p.diagnostics.iter().any(|d| d.code == "RecursionLimit"));

        // 1000 nested right-associative powers `x^x^x^...`.
        let deep_pow = vec!["x"; 1000].join("^");
        let out_pow = parse(&deep_pow, &dot);
        assert!(out_pow.ast.has_errors());
        assert!(
            out_pow
                .diagnostics
                .iter()
                .any(|d| d.code == "RecursionLimit")
        );

        // 1000 nested unary minuses `---...x`.
        let deep_neg = format!("{}x", "-".repeat(1000));
        let out_neg = parse(&deep_neg, &dot);
        assert!(out_neg.ast.has_errors());

        // 2000 left-associative additions `1 + 1 + ...` parse & lower cleanly without stack overflow!
        let long_sum = vec!["1"; 2000].join("+");
        let out_sum = parse(&long_sum, &dot);
        assert!(!out_sum.ast.has_errors());
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let lowered = lower(&out_sum.ast, &mut arena, &mut syms, &EvalContext::default()).unwrap();
        assert!(matches!(arena.get(lowered), mathrix_ir::Node::Add(xs) if xs.len() == 2000));

        // Unclosed paren & call MUST set `ast.has_errors() == true`!
        for broken in ["(1 + 2", "sin(x", "log(2, 8"] {
            let out = parse(broken, &dot);
            assert!(out.ast.has_errors(), "`{broken}` must set ast.has_errors()");
            let mut a = Arena::default();
            let mut s = SymbolTable::new();
            assert!(lower(&out.ast, &mut a, &mut s, &EvalContext::default()).is_err());
        }
    }

    #[test]
    fn adversarial_print_code_roundtrips() {
        let cases = [
            "(-2)^x",
            "(a + b)/(c + d)",
            "r = 1 + cos(theta)",
            "-x^2",
            "2^(3^4)",
            "--x",
            "(-2)^(-3)",
        ];
        for src in cases {
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext::default();

            let p1 = parse_dot(src);
            assert!(!p1.ast.has_errors(), "failed parsing `{src}`");
            let id1 = lower(&p1.ast, &mut arena, &mut syms, &ctx).unwrap();
            let code1 = print_code(&to_display(&arena, &syms, id1, &DisplayOptions::default()));

            let p2 = parse_dot(&code1);
            assert!(
                !p2.ast.has_errors(),
                "failed reparsing `{code1}` from `{src}`: {:?}",
                p2.diagnostics
            );
            let id2 = lower(&p2.ast, &mut arena, &mut syms, &ctx).unwrap();
            let code2 = print_code(&to_display(&arena, &syms, id2, &DisplayOptions::default()));
            assert_eq!(code1, code2, "non-idempotent print_code for `{src}`");
        }
    }
}
