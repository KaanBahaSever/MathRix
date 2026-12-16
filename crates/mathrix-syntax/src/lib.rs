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
}
