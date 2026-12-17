#![forbid(unsafe_code)]

//! Brutal adversarial edge-case test suite for `mathrix-mathlayout` + `mathrix-export`:
//! - Deeply nested fractions, radicals, limits, integrals, and matrices: zero NaN/Inf/panic + `hit_test`
//! - HTML+MathML XSS escaping (`<>\"'&`), CSV quoting/escaping, empty worksheet exports
//! - Matrix, limit, and integral LaTeX / Typst / MathML / SVG outputs

use std::collections::BTreeMap;

use mathrix_export::{ExportFormat, export_expression, export_worksheet, parse_to_dnode};
use mathrix_mathlayout::{MathMetrics, hit_test, layout_dnode};
use mathrix_proto::{
    CellCacheDto, CellKindDto, WorksheetCellDto, WorksheetDoc, WorksheetSettingsDto,
};

#[test]
fn adv_deep_nested_2d_layout_has_no_nan_inf_or_panic_and_hit_tests() {
    let metrics = MathMetrics::default_tex();
    let nasty_exprs = [
        "1/(1 + 1/(1 + 1/(1 + 1/(1 + 1/(1 + x)))))",
        "sqrt(1 + sqrt(2 + sqrt(3 + sqrt(4 + sqrt(5 + x)))))",
        "integrate(limit((sin(x)/x)^2, x, 0) / (1 + x^2), x, 0, inf)",
        "[[1/(x+1), sqrt(2+x)], [integrate(sin(x), x, 0, pi), limit(1/x, x, 0, \"+\")]]",
        "[[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16]]",
        "convert(9.81, \"m/s^2\", \"ft/s^2\")",
    ];
    for expr in nasty_exprs {
        let dnode = parse_to_dnode(expr).unwrap_or_else(|e| panic!("failed `{expr}`: {e}"));
        let mbox = layout_dnode(&dnode, 20.0, &metrics);
        assert!(
            mbox.is_geometrically_valid(),
            "invalid geometry (NaN/Inf/negative) for `{expr}`"
        );
        assert!(mbox.width > 0.0 && mbox.height() > 0.0);
        // Exercise `hit_test` across corners and center without panicking!
        let _ = hit_test(&mbox, 0.0, 0.0);
        let _ = hit_test(&mbox, mbox.width * 0.5, mbox.height() * 0.5);
        let _ = hit_test(&mbox, -100.0, 9999.0);
    }
}

#[test]
fn adv_html_mathml_xss_and_csv_escaping_and_empty_worksheet() {
    // 1. Adversarial worksheet with XSS payload in title, note, and cell cache!
    let xss_title = r#"Test <script>alert("xss"&'1')</script>"#;
    let doc = WorksheetDoc {
        format: "mathrix-worksheet".to_owned(),
        format_version: "1.0".to_owned(),
        title: xss_title.to_owned(),
        settings: WorksheetSettingsDto::default(),
        definitions: Vec::new(),
        assumptions: Vec::new(),
        cells: vec![
            WorksheetCellDto {
                id: "c1".to_owned(),
                kind: CellKindDto::Note,
                input_code: String::new(),
                note_markdown: Some(
                    r#"Note with <b>html</b>, "quotes", and commas, here"#.to_owned(),
                ),
                ai_authored: false,
                plot: None,
                cache: None,
                extra: BTreeMap::new(),
            },
            WorksheetCellDto {
                id: "c2".to_owned(),
                kind: CellKindDto::Math,
                input_code: "[[1, 2], [3, 4]]".to_owned(),
                note_markdown: None,
                ai_authored: false,
                plot: None,
                cache: Some(CellCacheDto {
                    build_id: "test".to_owned(),
                    input_hash: "abc".to_owned(),
                    exact_code: Some("[[1, 2], [3, 4]]".to_owned()),
                    exact_unicode: None,
                    decimal_guaranteed: None,
                    extra: BTreeMap::new(),
                }),
                extra: BTreeMap::new(),
            },
        ],
        extra: BTreeMap::new(),
    };

    let html = export_worksheet(&doc, ExportFormat::HtmlMathMl).unwrap();
    assert!(
        !html.contains("<script>"),
        "XSS <script> tag MUST be escaped in HTML export: {html}"
    );
    assert!(
        !html.contains("<b>html</b>"),
        "Raw HTML inside Note cell MUST be escaped in HTML export: {html}"
    );
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("<mtable>"));

    // CSV must properly quote fields containing commas and double double-quotes `""`!
    let csv = export_worksheet(&doc, ExportFormat::Csv).unwrap();
    assert!(
        csv.contains("\"[[1, 2], [3, 4]]\""),
        "CSV must quote matrix commas: {csv}"
    );
    assert!(
        csv.contains("\"\""),
        "CSV must escape embedded quotes as doubled quotes: {csv}"
    );

    // 2. Empty worksheet across all 7 export formats must NEVER panic!
    let empty_doc = WorksheetDoc {
        format: "mathrix-worksheet".to_owned(),
        format_version: "1.0".to_owned(),
        title: "Empty".to_owned(),
        settings: WorksheetSettingsDto::default(),
        definitions: Vec::new(),
        assumptions: Vec::new(),
        cells: Vec::new(),
        extra: BTreeMap::new(),
    };
    for fmt in [
        ExportFormat::Latex,
        ExportFormat::Typst,
        ExportFormat::Markdown,
        ExportFormat::HtmlMathMl,
        ExportFormat::Svg,
        ExportFormat::Csv,
        ExportFormat::Json,
    ] {
        let out = export_worksheet(&empty_doc, fmt);
        assert!(
            out.is_ok(),
            "empty worksheet export failed for {fmt:?}: {out:?}"
        );
    }
}

#[test]
fn adv_matrix_limit_integral_exports_across_latex_typst_mathml_svg() {
    // Matrix
    let m_tex = export_expression("[[1, 2], [3, 4]]", ExportFormat::Latex).unwrap();
    assert_eq!(m_tex, r"\begin{bmatrix}1 & 2 \\ 3 & 4\end{bmatrix}");
    let m_typ = export_expression("[[1, 2], [3, 4]]", ExportFormat::Typst).unwrap();
    assert_eq!(m_typ, "mat(1, 2; 3, 4)");
    let m_html = export_expression("[[1, 2], [3, 4]]", ExportFormat::HtmlMathMl).unwrap();
    assert!(m_html.contains("<mtable>") && m_html.contains("<mtr>") && m_html.contains("<mtd>"));
    let m_svg = export_expression("[[1, 2], [3, 4]]", ExportFormat::Svg).unwrap();
    assert!(m_svg.starts_with("<svg") && m_svg.contains("</svg>") && !m_svg.contains("NaN"));

    // Definite integral
    let i_tex = export_expression("integrate(sin(x), x, 0, pi)", ExportFormat::Latex).unwrap();
    assert!(i_tex.contains(r"\int_{0}^{\pi}"));
    let i_typ = export_expression("integrate(sin(x), x, 0, pi)", ExportFormat::Typst).unwrap();
    assert!(i_typ.contains("integral_(0)^(pi)"));
    let i_svg = export_expression("integrate(sin(x), x, 0, pi)", ExportFormat::Svg).unwrap();
    assert!(i_svg.contains("<path") && !i_svg.contains("NaN"));

    // Limit
    let l_tex = export_expression("limit(sin(x)/x, x, 0)", ExportFormat::Latex).unwrap();
    assert!(l_tex.contains(r"\lim_{x \to 0}"));
    let l_typ = export_expression("limit(sin(x)/x, x, 0)", ExportFormat::Typst).unwrap();
    assert!(l_typ.contains("lim_(x -> 0)"));
}
