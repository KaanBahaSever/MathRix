#![forbid(unsafe_code)]

//! GPUI-independent `TeX` & OpenType `MATH` 2D mathematical box layout engine for MathRix
//! (ADR-0002, `02-ui-and-2d-editor.md` §3).
//!
//! Strictly **`MIT OR Apache-2.0`** with zero GPUI or copyleft dependencies so downstream apps,
//! exporters, and standalone scientific tools can reuse the exact same publication-grade 2D
//! mathematical box layout:
//! - [`MathMetrics`]: `TeX` / STIX Two Math / Cambria Math proportions + live OpenType `MATH`
//!   constant extraction via [`MathMetrics::from_opentype_bytes`].
//! - [`MathBox`] & [`LayoutItem`]: theme-independent display list (`GlyphRun`, `RuleRect`,
//!   `RadicalPath`, `StretchyDelim`) tagged only with semantic [`ColorRole`]s.
//! - [`layout_dnode`], [`layout_dnode_with_role`], [`layout_equation_pair`]: stacked fractions,
//!   true 2D radicals & nth roots, lifted superscripts & lowered subscripts, auto-stretching
//!   parentheses & absolute-value bars, upright operator names (`sin`, `cos`, `ln`, `diff`,
//!   `solve`), and thin-space grouped integers.
//! - [`hit_test`]: closest leaf item lookup (foundation for Sprint 5's interactive 2D cursor).
//! - [`to_svg`]: standalone, zero-dependency SVG serialization.

mod box_model;
mod layout;
mod metrics;
pub mod raster;
pub mod stix_font;

pub use box_model::{ColorRole, DelimKind, FontStyle, LayoutItem, MathBox, MathStyle};
pub use layout::{
    attach_source_spans, hit_test, layout_dnode, layout_dnode_with_role, layout_equation_pair,
    layout_equation_pair_with_role, to_svg, to_svg as layout_to_svg,
};
pub use metrics::{LayoutError, MathMetrics};
pub use raster::{
    RasterPalette, RasterResult, paint_math_box_onto_pixmap, render_math_box_pixmap,
    render_math_box_png,
};
pub use stix_font::{PlacedGlyph, STIX_TWO_MATH_OTF, StixMathFont, VerticalConstruction};

#[cfg(test)]
mod tests {
    use mathrix_ir::{Arena, DisplayOptions, EvalContext, SymbolTable, lower, to_display};
    use mathrix_syntax::{ParseConfig, parse};
    use proptest::prelude::*;

    use super::*;

    fn parse_to_dnode(src: &str) -> mathrix_ir::DNode {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let parsed = parse(src, &ParseConfig::default());
        assert!(
            !parsed.ast.has_errors(),
            "parse error on `{src}`: {:?}",
            parsed.diagnostics
        );
        let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        to_display(&arena, &syms, id, &DisplayOptions::default())
    }

    #[test]
    fn fraction_geometry_numerator_strictly_above_bar_strictly_above_denominator() {
        let metrics = MathMetrics::default_tex();
        let dnode = parse_to_dnode("(sqrt(2) + sqrt(6)) / 4");
        let b = layout_dnode(&dnode, 24.0, &metrics);
        assert!(b.is_geometrically_valid());
        assert!(b.width > 0.0 && b.height() > 24.0);

        // Locate the fraction vinculum (the widest `RuleRect`, spanning both numerator & denominator).
        let bar = b
            .items
            .iter()
            .filter_map(|it| match it {
                LayoutItem::RuleRect {
                    x,
                    y,
                    width,
                    height,
                    ..
                } => Some((*x, *y, *width, *height)),
                _ => None,
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .expect("fraction must emit a horizontal RuleRect");
        let (_, bar_top, _, bar_h) = bar;
        let bar_bot = bar_top + bar_h;

        let mut found_num = false;
        let mut found_den = false;
        for it in &b.items {
            if let LayoutItem::GlyphRun {
                y, font_size, text, ..
            } = it
            {
                if text == "2" || text == "6" {
                    assert!(
                        *y < bar_top,
                        "numerator `{text}` baseline y={y} must lie strictly above bar_top={bar_top}"
                    );
                    found_num = true;
                }
                if text == "4" {
                    let top_approx = *y - *font_size * 0.72;
                    assert!(
                        top_approx > bar_bot,
                        "denominator `4` top={top_approx} must lie strictly below bar_bot={bar_bot}"
                    );
                    found_den = true;
                }
            }
        }
        assert!(found_num && found_den);
    }

    #[test]
    fn radical_and_nth_root_overbar_strictly_above_radicand_with_valid_hook() {
        let metrics = MathMetrics::default_tex();
        for src in ["sqrt(3 + 2*sqrt(2))", "cbrt(x^2 + 1)", "nthroot(4, x + 1)"] {
            let dnode = parse_to_dnode(src);
            let b = layout_dnode(&dnode, 22.0, &metrics);
            assert!(b.is_geometrically_valid(), "invalid geometry for `{src}`");

            let overbar_y = b
                .items
                .iter()
                .filter_map(|it| match it {
                    LayoutItem::RuleRect { y, height, .. } => Some(*y + *height),
                    _ => None,
                })
                .fold(f32::INFINITY, f32::min);
            assert!(overbar_y.is_finite(), "radical `{src}` missing overbar");

            let has_hook = b.items.iter().any(
                |it| matches!(it, LayoutItem::RadicalPath { points, .. } if points.len() >= 4),
            );
            assert!(has_hook, "radical `{src}` missing vector hook");

            // Radicand glyphs inside the root sit below the outer overbar.
            let any_below = b
                .items
                .iter()
                .any(|it| matches!(it, LayoutItem::GlyphRun { y, .. } if *y > overbar_y));
            assert!(any_below, "radicand must sit below overbar for `{src}`");
        }
    }

    #[test]
    fn stretchy_delimiters_embrace_tall_fractions_and_abs() {
        let metrics = MathMetrics::default_tex();
        let inner_dnode = parse_to_dnode("(x + 1) / (x - 1)");
        let inner_box = layout_dnode(&inner_dnode, 24.0, &metrics);

        let abs_dnode = parse_to_dnode("abs((x + 1) / (x - 1))");
        let abs_box = layout_dnode(&abs_dnode, 24.0, &metrics);
        assert!(abs_box.is_geometrically_valid());

        let pipes: Vec<f32> = abs_box
            .items
            .iter()
            .filter_map(|it| match it {
                LayoutItem::StretchyDelim {
                    kind: DelimKind::Pipe,
                    height,
                    ..
                } => Some(*height),
                _ => None,
            })
            .collect();
        assert_eq!(pipes.len(), 2, "abs(...) must emit 2 stretchy Pipe delims");
        for h in pipes {
            assert!(
                h >= inner_box.height() - 1e-3,
                "stretchy pipe height {h} must be >= child height {}",
                inner_box.height()
            );
        }

        let sin_frac = parse_to_dnode("sin((x + 1) / 2)");
        let sin_box = layout_dnode(&sin_frac, 24.0, &metrics);
        assert!(sin_box.is_geometrically_valid());
        let parens: Vec<f32> = sin_box
            .items
            .iter()
            .filter_map(|it| match it {
                LayoutItem::StretchyDelim {
                    kind: DelimKind::LParen | DelimKind::RParen,
                    height,
                    ..
                } => Some(*height),
                _ => None,
            })
            .collect();
        assert_eq!(parens.len(), 2);
        assert!(parens[0] > 28.0 && (parens[0] - parens[1]).abs() < 1e-3);
    }

    #[test]
    fn roman_functions_italic_variables_superscripts_subscripts_and_equation_pair() {
        let metrics = MathMetrics::default_tex();
        let dnode = parse_to_dnode("x^3 * cos(x) + 3 * x^2 * sin(x)");
        let b = layout_dnode(&dnode, 22.0, &metrics);
        assert!(b.is_geometrically_valid());

        // Named trig functions MUST be upright Roman; `x` MUST be Italic!
        assert!(b.items.iter().any(|it| matches!(
            it,
            LayoutItem::GlyphRun {
                style: FontStyle::Roman,
                text,
                ..
            } if text == "cos"
        )));
        assert!(b.items.iter().any(|it| matches!(
            it,
            LayoutItem::GlyphRun {
                style: FontStyle::Roman,
                text,
                ..
            } if text == "sin"
        )));
        assert!(b.items.iter().any(|it| matches!(
            it,
            LayoutItem::GlyphRun {
                style: FontStyle::Italic,
                text,
                ..
            } if text == "x"
        )));

        // Nested power `2^(2^30)` lifts inner exponent progressively higher!
        let tower = layout_dnode(&parse_to_dnode("2^(2^30)"), 22.0, &metrics);
        assert!(tower.is_geometrically_valid());
        let runs: Vec<(f32, f32, &str)> = tower
            .items
            .iter()
            .filter_map(|it| match it {
                LayoutItem::GlyphRun {
                    y, font_size, text, ..
                } => Some((*y, *font_size, text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(runs.len(), 3);
        assert!(runs[0].0 > runs[1].0 && runs[1].0 > runs[2].0);
        assert!(runs[0].1 > runs[1].1 && runs[1].1 > runs[2].1);

        // `layout_equation_pair` formats `x₁ = 2 - sqrt(2)` cleanly with lowered subscript `1`.
        let root_rhs = parse_to_dnode("2 - sqrt(2)");
        let pair = layout_equation_pair("x₁", &root_rhs, 22.0, &metrics);
        assert!(pair.is_geometrically_valid());
        assert!(pair.items.iter().any(|it| matches!(
            it,
            LayoutItem::GlyphRun {
                style: FontStyle::Italic,
                text,
                ..
            } if text == "x"
        )));
        assert!(pair.items.iter().any(|it| matches!(
            it,
            LayoutItem::GlyphRun {
                style: FontStyle::Roman,
                text,
                ..
            } if text == "="
        )));
        assert!(hit_test(&pair, 5.0, pair.ascent * 0.5).is_some());

        // Long integer grouping (> 12 digits inserts U+2009 thin space).
        let big = layout_dnode(&parse_to_dnode("123456789012345"), 20.0, &metrics);
        assert!(big.items.iter().any(|it| matches!(
            it,
            LayoutItem::GlyphRun { text, .. } if text == "123\u{2009}456\u{2009}789\u{2009}012\u{2009}345"
        )));

        // Standalone SVG output contains valid `<svg` wrapper and closing tag.
        let svg = to_svg(&pair, "#0F172A", "#64748B");
        assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"));
        assert!(svg.contains("<text ") && svg.contains("<path ") && svg.contains("<rect "));
    }

    #[test]
    fn from_opentype_bytes_rejects_invalid_bytes_and_reads_system_cambria_if_present() {
        assert!(matches!(
            MathMetrics::from_opentype_bytes(b"not a font"),
            Err(LayoutError::InvalidFont(_))
        ));
        // If Windows Cambria Math is present on this developer machine, verify real MATH parsing!
        let cambria = std::path::Path::new(r"C:\Windows\Fonts\cambria.ttc");
        if let Ok(bytes) = std::fs::read(cambria) {
            let parsed = MathMetrics::from_opentype_bytes(&bytes)
                .expect("Cambria Math TTC must contain valid OpenType MATH constants");
            assert!(parsed.axis_height > 0.10 && parsed.axis_height < 0.50);
            assert!(parsed.fraction_rule_thickness > 0.02 && parsed.fraction_rule_thickness < 0.15);
            assert!(parsed.script_scale > 0.50 && parsed.script_scale < 0.90);
        }
    }

    #[derive(Clone, Debug)]
    enum GenLayoutExpr {
        Int(i32),
        HugeInt,
        Var(&'static str),
        Pi,
        E,
        I,
        Add(Box<GenLayoutExpr>, Box<GenLayoutExpr>),
        Sub(Box<GenLayoutExpr>, Box<GenLayoutExpr>),
        Mul(Box<GenLayoutExpr>, Box<GenLayoutExpr>),
        Div(Box<GenLayoutExpr>, Box<GenLayoutExpr>),
        Pow(Box<GenLayoutExpr>, Box<GenLayoutExpr>),
        Sqrt(Box<GenLayoutExpr>),
        NthRoot(u8, Box<GenLayoutExpr>),
        Abs(Box<GenLayoutExpr>),
        Sin(Box<GenLayoutExpr>),
        Ln(Box<GenLayoutExpr>),
        Neg(Box<GenLayoutExpr>),
    }

    impl GenLayoutExpr {
        fn to_src(&self) -> String {
            match self {
                Self::Int(n) => format!("{n}"),
                Self::HugeInt => "1234567890123456789".to_owned(),
                Self::Var(s) => (*s).to_owned(),
                Self::Pi => "pi".to_owned(),
                Self::E => "e".to_owned(),
                Self::I => "i".to_owned(),
                Self::Add(a, b) => format!("({} + {})", a.to_src(), b.to_src()),
                Self::Sub(a, b) => format!("({} - {})", a.to_src(), b.to_src()),
                Self::Mul(a, b) => format!("({} * {})", a.to_src(), b.to_src()),
                Self::Div(a, b) => format!("({}) / ({})", a.to_src(), b.to_src()),
                Self::Pow(a, b) => format!("({})^({})", a.to_src(), b.to_src()),
                Self::Sqrt(a) => format!("sqrt({})", a.to_src()),
                Self::NthRoot(n, a) => format!("nthroot({n}, {})", a.to_src()),
                Self::Abs(a) => format!("abs({})", a.to_src()),
                Self::Sin(a) => format!("sin({})", a.to_src()),
                Self::Ln(a) => format!("ln({})", a.to_src()),
                Self::Neg(a) => format!("-({})", a.to_src()),
            }
        }
    }

    fn arb_layout_expr() -> impl Strategy<Value = GenLayoutExpr> {
        let leaf = prop_oneof![
            (-20i32..=20).prop_map(GenLayoutExpr::Int),
            Just(GenLayoutExpr::HugeInt),
            prop_oneof![Just("x"), Just("y"), Just("theta"), Just("x_1")]
                .prop_map(GenLayoutExpr::Var),
            Just(GenLayoutExpr::Pi),
            Just(GenLayoutExpr::E),
            Just(GenLayoutExpr::I),
        ];
        leaf.prop_recursive(3, 18, 2, |inner| {
            prop_oneof![
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenLayoutExpr::Add(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenLayoutExpr::Sub(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenLayoutExpr::Mul(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenLayoutExpr::Div(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenLayoutExpr::Pow(Box::new(a), Box::new(b))),
                inner.clone().prop_map(|a| GenLayoutExpr::Sqrt(Box::new(a))),
                (3u8..=5, inner.clone()).prop_map(|(n, a)| GenLayoutExpr::NthRoot(n, Box::new(a))),
                inner.clone().prop_map(|a| GenLayoutExpr::Abs(Box::new(a))),
                inner.clone().prop_map(|a| GenLayoutExpr::Sin(Box::new(a))),
                inner.clone().prop_map(|a| GenLayoutExpr::Ln(Box::new(a))),
                inner.prop_map(|a| GenLayoutExpr::Neg(Box::new(a))),
            ]
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// 512 randomized `DNode` layout tests: guarantees zero panics, strictly finite & positive
        /// box metrics, valid item coordinates, working `hit_test`, and well-formed SVG output!
        #[test]
        fn prop_arbitrary_dnode_layout_is_finite_valid_and_renders_svg(
            expr in arb_layout_expr(),
            font_size in 10.0f32..=42.0,
        ) {
            let src = expr.to_src();
            let dnode = parse_to_dnode(&src);
            let metrics = MathMetrics::default_tex();
            let mbox = layout_dnode(&dnode, font_size, &metrics);

            prop_assert!(
                mbox.is_geometrically_valid(),
                "invalid MathBox geometry for `{}` (fs={}): {:?}",
                src,
                font_size,
                mbox
            );
            prop_assert!(mbox.width > 0.0, "zero width for `{}`", src);
            prop_assert!(mbox.height() > 0.0, "zero height for `{}`", src);
            prop_assert!(!mbox.items.is_empty(), "empty items for `{}`", src);

            let hit = hit_test(&mbox, mbox.width * 0.5, mbox.height() * 0.5);
            prop_assert!(hit.is_some());

            let svg = to_svg(&mbox, "#0F172A", "#64748B");
            prop_assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"));
            prop_assert!(!svg.contains("NaN") && !svg.contains("inf"));
        }
    }

    #[test]
    fn single_line_radical_and_diff_parens_stay_baseline_balanced() {
        let metrics = MathMetrics::stix_two_math();
        let fs = 24.0_f32;

        // 1. `sqrt(8) + 2`: base radical glyph stays tight on baseline (no droop > ~2px below line descent).
        let sqrt8 = layout_dnode(&parse_to_dnode("sqrt(8) + 2"), fs, &metrics);
        assert!(sqrt8.is_geometrically_valid());
        assert!(
            sqrt8.descent <= fs * 0.35,
            "sqrt(8)+2 descent {:.2} droops too far below baseline (fs={fs})",
            sqrt8.descent
        );
        assert!(
            sqrt8.height() <= fs * 1.55,
            "sqrt(8)+2 height {:.2} unexpectedly inflated (fs={fs})",
            sqrt8.height()
        );

        // 2. `diff(x^3 * sin(x), x)`: single-line parens stay base-sized on baseline + breathing room after `diff`.
        let diff_box = layout_dnode(&parse_to_dnode("diff(x^3 * sin(x), x)"), fs, &metrics);
        assert!(diff_box.is_geometrically_valid());
        let stretchy_count = diff_box
            .items
            .iter()
            .filter(|it| matches!(it, LayoutItem::StretchyDelim { .. }))
            .count();
        assert_eq!(
            stretchy_count, 0,
            "diff(x^3 * sin(x), x) must use base-size parens, not stretchy tall variants"
        );
        assert!(
            diff_box.descent <= fs * 0.35,
            "diff(x^3 * sin(x), x) descent {:.2} droops below baseline (fs={fs})",
            diff_box.descent
        );

        // Verify clean gap between `diff` and opening `(` (>= 0.04 em).
        let diff_end = diff_box.items.iter().find_map(|it| match it {
            LayoutItem::GlyphRun { x, width, text, .. } if text == "diff" => Some(*x + *width),
            _ => None,
        });
        let lparen_x = diff_box.items.iter().find_map(|it| match it {
            LayoutItem::GlyphRun { x, text, .. } if text == "(" => Some(*x),
            _ => None,
        });
        let (Some(de), Some(lx)) = (diff_end, lparen_x) else {
            panic!("expected upright `diff` and base `(` glyph runs");
        };
        assert!(
            lx - de >= fs * 0.04,
            "expected breathing gap between `diff` (end={de:.2}) and `(` (x={lx:.2})"
        );

        // 3. Tall radicand `sqrt((x^2 + 1)/(x - 1))` MUST still stretch!
        let tall_rad = layout_dnode(&parse_to_dnode("sqrt((x^2 + 1)/(x - 1))"), fs, &metrics);
        assert!(tall_rad.is_geometrically_valid());
        assert!(
            tall_rad.height() > fs * 1.9,
            "tall fraction radical should still stretch cleanly, got {:.2}",
            tall_rad.height()
        );

        // Render high-DPI PNG previews into `target/debug/` when present for live visual QA.
        let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("debug");
        if out_dir.is_dir() {
            let pal = RasterPalette::publication_black();
            let bg = Some([255, 255, 255, 255]);
            if let Some(r) = render_math_box_pixmap(&sqrt8, &pal, 3.0, bg) {
                let _ = r.pixmap.save_png(out_dir.join("stix_fix_sqrt8.png"));
            }
            if let Some(r) = render_math_box_pixmap(&diff_box, &pal, 3.0, bg) {
                let _ = r.pixmap.save_png(out_dir.join("stix_fix_diff.png"));
            }
        }
    }
}
