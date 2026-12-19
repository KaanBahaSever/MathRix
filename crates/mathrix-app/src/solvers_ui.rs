//! Interactive form-based `Solvers / Çözücüler` studio page (Sprint 14B).
//!
//! Provides 6 student- and engineer-friendly guided wizards without memorizing code syntax:
//! 1. **Equation Solver** — equation + variable + quick presets -> 2D roots & steps.
//! 2. **Triangle Solver** (Microsoft Math classic!) — live vector `A,B,C / a,b,c` diagram + 6
//!    labeled fields (`SSS`, `SAS`, `ASA`, `AAS`, ambiguous 2-solution `SSA`) via `mathrix-geom`.
//! 3. **Matrix Calculator** — `2×2`, `3×3`, `4×4` interactive grid, presets (`Identity`,
//!    `Hilbert`, `Symmetric`, `Rotation`), and 10 one-click ops (`det`, `A⁻¹`, `RREF`, `rank`,
//!    `trace`, `Aᵀ`, `eig`, `LU`, `QR`, `SVD`).
//! 4. **Unit Converter** (Microsoft Math classic!) — 10 physical categories, clickable From/To
//!    unit pills, `⇄` swap, exact rational/π + decimal output via `mathrix-units`.
//! 5. **Calculus & ODE Wizard** — 6 modes (`diff`, indefinite/definite `integrate`, `limit`,
//!    symbolic `dsolve`, numerical `rk45`) with explicitly labeled inputs.
//! 6. **Number Theory & Stats** — simultaneous integer profile (`isprime`, `factor`, `φ(n)`,
//!    `divisors`), modular arithmetic (`modpow`, `modinv`, `gcd/lcm`), and live descriptive stats.

use std::f64::consts::PI;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{
    Bounds, Context, Entity, PathBuilder, Pixels, SharedString, Window, canvas, div, point,
    prelude::*, px,
};
use mathrix_editor::render_math_box;
use mathrix_geom::{TriangleKind, TriangleSolution, solve_triangle};
use mathrix_mathlayout::ColorRole;
use mathrix_num::Rational;
use mathrix_proto::{EvalOpts, GoalDto, LangDto, RequestBody, ResultDto, StepLevelDto};
use mathrix_syntax::ParseConfig;
use mathrix_theme::Theme;
use mathrix_units::{ConvertedValue, convert_f64, convert_rational};

use crate::input::{ExprInput, InputPalette};
use crate::theme_adapter::{CODE_FONT_FAMILY, MATH_FONT_FAMILY, card_shadow, to_gpui};
use crate::workspace::MathrixWorkspace;

/// Active tool inside the `Solvers / Çözücüler` studio.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum SolverTool {
    #[default]
    Equation,
    Triangle,
    Matrix,
    Units,
    CalculusOde,
    NumberStats,
}

impl SolverTool {
    pub(crate) const ALL: [Self; 6] = [
        Self::Equation,
        Self::Triangle,
        Self::Matrix,
        Self::Units,
        Self::CalculusOde,
        Self::NumberStats,
    ];

    pub(crate) const fn label(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Equation, true) => "Denklem Çözücü",
            (Self::Equation, false) => "Equation Solver",
            (Self::Triangle, true) => "Üçgen Çözücü",
            (Self::Triangle, false) => "Triangle Solver",
            (Self::Matrix, true) => "Matris Hesaplayıcı",
            (Self::Matrix, false) => "Matrix Calculator",
            (Self::Units, true) => "Birim Dönüştürücü",
            (Self::Units, false) => "Unit Converter",
            (Self::CalculusOde, true) => "Kalkülüs & ODE",
            (Self::CalculusOde, false) => "Calculus & ODE",
            (Self::NumberStats, true) => "Sayılar & İstatistik",
            (Self::NumberStats, false) => "Number Theory & Stats",
        }
    }

    pub(crate) const fn subtitle(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Equation, true) => "Tam kökler ve adım adım çözüm",
            (Self::Equation, false) => "Exact roots & step-by-step",
            (Self::Triangle, _) => "SSS · SAS · ASA · AAS · SSA",
            (Self::Matrix, _) => "2×2 · 3×3 · 4×4 · det · eig · SVD",
            (Self::Units, true) => "10 kategori · tam 2019 SI",
            (Self::Units, false) => "10 categories · exact 2019 SI",
            (Self::CalculusOde, true) => "Türev · İntegral · Limit · ODE",
            (Self::CalculusOde, false) => "Diff · Integral · Limit · ODE",
            (Self::NumberStats, true) => "Asal · Modüler · İstatistik",
            (Self::NumberStats, false) => "Primes · Modular · Data Stats",
        }
    }
}

/// Physical unit category in the Unit Converter tool.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum UnitCategory {
    #[default]
    Length,
    Mass,
    Time,
    Temperature,
    Speed,
    Force,
    Pressure,
    Energy,
    Power,
    Angle,
}

impl UnitCategory {
    pub(crate) const ALL: [Self; 10] = [
        Self::Length,
        Self::Mass,
        Self::Time,
        Self::Temperature,
        Self::Speed,
        Self::Force,
        Self::Pressure,
        Self::Energy,
        Self::Power,
        Self::Angle,
    ];

    pub(crate) const fn label(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Length, true) => "Uzunluk",
            (Self::Length, false) => "Length",
            (Self::Mass, true) => "Kütle",
            (Self::Mass, false) => "Mass",
            (Self::Time, true) => "Zaman",
            (Self::Time, false) => "Time",
            (Self::Temperature, true) => "Sıcaklık",
            (Self::Temperature, false) => "Temperature",
            (Self::Speed, true) => "Hız",
            (Self::Speed, false) => "Speed",
            (Self::Force, true) => "Kuvvet",
            (Self::Force, false) => "Force",
            (Self::Pressure, true) => "Basınç",
            (Self::Pressure, false) => "Pressure",
            (Self::Energy, true) => "Enerji",
            (Self::Energy, false) => "Energy",
            (Self::Power, true) => "Güç",
            (Self::Power, false) => "Power",
            (Self::Angle, true) => "Açı",
            (Self::Angle, false) => "Angle",
        }
    }

    pub(crate) const fn units(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Length => &[
                ("mm", "mm"),
                ("cm", "cm"),
                ("m", "m"),
                ("km", "km"),
                ("in", "in"),
                ("ft", "ft"),
                ("yd", "yd"),
                ("mi", "mi"),
                ("nmi", "nmi"),
            ],
            Self::Mass => &[
                ("mg", "mg"),
                ("g", "g"),
                ("kg", "kg"),
                ("t", "t"),
                ("oz", "oz"),
                ("lb", "lb"),
            ],
            Self::Time => &[
                ("ms", "ms"),
                ("s", "s"),
                ("min", "min"),
                ("h", "h"),
                ("day", "day"),
            ],
            Self::Temperature => &[("C", "°C"), ("F", "°F"), ("K", "K")],
            Self::Speed => &[
                ("m/s", "m/s"),
                ("km/h", "km/h"),
                ("mph", "mph"),
                ("kn", "kn"),
            ],
            Self::Force => &[
                ("mN", "mN"),
                ("N", "N"),
                ("kN", "kN"),
                ("MN", "MN"),
                ("lbf", "lbf"),
            ],
            Self::Pressure => &[
                ("Pa", "Pa"),
                ("kPa", "kPa"),
                ("MPa", "MPa"),
                ("bar", "bar"),
                ("atm", "atm"),
                ("psi", "psi"),
            ],
            Self::Energy => &[
                ("J", "J"),
                ("kJ", "kJ"),
                ("MJ", "MJ"),
                ("Wh", "Wh"),
                ("kWh", "kWh"),
                ("cal", "cal"),
                ("kcal", "kcal"),
                ("eV", "eV"),
            ],
            Self::Power => &[
                ("mW", "mW"),
                ("W", "W"),
                ("kW", "kW"),
                ("MW", "MW"),
                ("GW", "GW"),
            ],
            Self::Angle => &[
                ("deg", "deg (°)"),
                ("rad", "rad"),
                ("arcmin", "arcmin"),
                ("arcsec", "arcsec"),
            ],
        }
    }

    pub(crate) const fn default_pair(self) -> (&'static str, &'static str) {
        match self {
            Self::Length => ("m", "ft"),
            Self::Mass => ("kg", "lb"),
            Self::Time => ("h", "s"),
            Self::Temperature => ("C", "F"),
            Self::Speed => ("km/h", "m/s"),
            Self::Force => ("kN", "lbf"),
            Self::Pressure => ("atm", "kPa"),
            Self::Energy => ("kWh", "MJ"),
            Self::Power => ("kW", "W"),
            Self::Angle => ("deg", "rad"),
        }
    }
}

/// Wizard mode inside `Calculus & ODE`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum CalcWizardMode {
    #[default]
    Diff,
    IndefInt,
    DefInt,
    Limit,
    Dsolve,
    Rk45,
}

impl CalcWizardMode {
    pub(crate) const ALL: [Self; 6] = [
        Self::Diff,
        Self::IndefInt,
        Self::DefInt,
        Self::Limit,
        Self::Dsolve,
        Self::Rk45,
    ];

    pub(crate) const fn label(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Diff, true) => "Türev",
            (Self::Diff, false) => "Derivative",
            (Self::IndefInt, true) => "Belirsiz İnt.",
            (Self::IndefInt, false) => "Indef. Integral",
            (Self::DefInt, true) => "Belirli İnt.",
            (Self::DefInt, false) => "Def. Integral",
            (Self::Limit, _) => "Limit",
            (Self::Dsolve, true) => "Sembolik ODE",
            (Self::Dsolve, false) => "Symbolic ODE",
            (Self::Rk45, true) => "Sayısal RK45",
            (Self::Rk45, false) => "Numeric RK45",
        }
    }
}

/// One-click Matrix operations supported by the Matrix Calculator.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MatrixOp {
    Det,
    Inv,
    Rref,
    Rank,
    Trace,
    Transpose,
    Eig,
    Lu,
    Qr,
    Svd,
}

impl MatrixOp {
    pub(crate) const ALL: [Self; 10] = [
        Self::Det,
        Self::Inv,
        Self::Rref,
        Self::Rank,
        Self::Trace,
        Self::Transpose,
        Self::Eig,
        Self::Lu,
        Self::Qr,
        Self::Svd,
    ];

    pub(crate) const fn button_label(self) -> &'static str {
        match self {
            Self::Det => "det",
            Self::Inv => "A⁻¹",
            Self::Rref => "RREF",
            Self::Rank => "rank",
            Self::Trace => "trace",
            Self::Transpose => "Aᵀ",
            Self::Eig => "eig",
            Self::Lu => "LU",
            Self::Qr => "QR",
            Self::Svd => "SVD",
        }
    }

    pub(crate) const fn fn_name(self) -> &'static str {
        match self {
            Self::Det => "det",
            Self::Inv => "inv",
            Self::Rref => "rref",
            Self::Rank => "rank",
            Self::Trace => "trace",
            Self::Transpose => "transpose",
            Self::Eig => "eig",
            Self::Lu => "lu",
            Self::Qr => "qr",
            Self::Svd => "svd",
        }
    }
}

/// Complete unit conversion output (exact rational/π + floating-point decimal).
#[derive(Clone, Debug)]
pub(crate) struct UnitConversionOutput {
    pub(crate) exact_code: String,
    pub(crate) decimal_display: String,
    pub(crate) worksheet_expr: String,
}

/// Descriptive statistics summary for a comma-separated dataset.
#[derive(Clone, Debug)]
pub(crate) struct StatsSummary {
    pub(crate) count: usize,
    pub(crate) mean: f64,
    pub(crate) median: f64,
    pub(crate) variance: f64,
    pub(crate) stddev: f64,
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) worksheet_expr: String,
}

/// Simultaneous 4-card integer inspection output.
#[derive(Clone, Debug)]
pub(crate) struct IntegerProfile {
    pub(crate) n_str: String,
    pub(crate) is_prime: String,
    pub(crate) factors: String,
    pub(crate) totient: String,
    pub(crate) divisors: String,
}

/// Parsed triangle solver outcome: congruence kind, 1 or 2 solutions, and canonical worksheet expr.
pub(crate) type TriangleSolveOutcome = (TriangleKind, Vec<TriangleSolution>, String);

/// Active state for the entire `Solvers / Çözücüler` studio page.
#[derive(Debug)]
pub(crate) struct SolversState {
    pub(crate) active_tool: SolverTool,
    // 1. Equation Solver
    pub(crate) eq_input: Entity<ExprInput>,
    pub(crate) eq_var: Entity<ExprInput>,
    pub(crate) eq_result: Option<Result<ResultDto, String>>,
    pub(crate) eq_worksheet_expr: Option<String>,
    // 2. Triangle Solver (a, b, c, A°, B°, C°)
    pub(crate) tri_a: Entity<ExprInput>,
    pub(crate) tri_b: Entity<ExprInput>,
    pub(crate) tri_c: Entity<ExprInput>,
    pub(crate) tri_ang_a: Entity<ExprInput>,
    pub(crate) tri_ang_b: Entity<ExprInput>,
    pub(crate) tri_ang_c: Entity<ExprInput>,
    pub(crate) tri_result: Option<Result<TriangleSolveOutcome, String>>,
    // 3. Matrix Calculator (up to 4×4 = 16 cells)
    pub(crate) mat_size: usize,
    pub(crate) mat_cells: Vec<Entity<ExprInput>>,
    pub(crate) mat_last_op: MatrixOp,
    pub(crate) mat_result: Option<Result<ResultDto, String>>,
    pub(crate) mat_worksheet_expr: Option<String>,
    // 4. Unit Converter
    pub(crate) unit_category: UnitCategory,
    pub(crate) unit_value: Entity<ExprInput>,
    pub(crate) unit_from: String,
    pub(crate) unit_to: String,
    // 5. Calculus & ODE Wizard
    pub(crate) calc_mode: CalcWizardMode,
    pub(crate) calc_expr: Entity<ExprInput>,
    pub(crate) calc_var: Entity<ExprInput>,
    pub(crate) calc_param_a: Entity<ExprInput>,
    pub(crate) calc_param_b: Entity<ExprInput>,
    pub(crate) calc_param_c: Entity<ExprInput>,
    pub(crate) calc_result: Option<Result<ResultDto, String>>,
    pub(crate) calc_worksheet_expr: Option<String>,
    // 6. Number Theory & Stats
    pub(crate) nt_n: Entity<ExprInput>,
    pub(crate) nt_profile: Option<Result<IntegerProfile, String>>,
    pub(crate) nt_mod_a: Entity<ExprInput>,
    pub(crate) nt_mod_b: Entity<ExprInput>,
    pub(crate) nt_mod_m: Entity<ExprInput>,
    pub(crate) nt_mod_result: Option<Result<ResultDto, String>>,
    pub(crate) nt_mod_worksheet_expr: Option<String>,
    pub(crate) stats_data: Entity<ExprInput>,
    // Pending async indicator
    pub(crate) busy: bool,
}

impl SolversState {
    pub(crate) fn new(
        palette: InputPalette,
        window: &Window,
        cx: &mut Context<'_, MathrixWorkspace>,
    ) -> Self {
        let mk = |placeholder: &'static str,
                  initial: &'static str,
                  size_px: f32,
                  cx: &mut Context<'_, MathrixWorkspace>| {
            cx.new(|cx| {
                let mut inp = ExprInput::new(placeholder, palette, cx);
                inp.set_text_size(size_px, cx);
                if !initial.is_empty() {
                    inp.set_text(initial, window, cx);
                }
                inp
            })
        };

        let eq_input = mk("x^2 - 5*x + 6 = 0", "x^2 - 5*x + 6 = 0", 14.0, cx);
        let eq_var = mk("x", "x", 13.5, cx);

        let tri_a = mk("a", "3", 13.5, cx);
        let tri_b = mk("b", "4", 13.5, cx);
        let tri_c = mk("c", "5", 13.5, cx);
        let tri_ang_a = mk("A°", "", 13.5, cx);
        let tri_ang_b = mk("B°", "", 13.5, cx);
        let tri_ang_c = mk("C°", "", 13.5, cx);

        let init_mat = [
            "2", "1", "0", "0", //
            "1", "2", "0", "0", //
            "0", "0", "1", "0", //
            "0", "0", "0", "1",
        ];
        let mat_cells: Vec<Entity<ExprInput>> =
            init_mat.iter().map(|&v| mk("0", v, 13.0, cx)).collect();

        let unit_value = mk("100", "100", 14.5, cx);

        let calc_expr = mk("x^3 * sin(x)", "x^3 * sin(x)", 14.0, cx);
        let calc_var = mk("x", "x", 13.0, cx);
        let calc_param_a = mk("0", "0", 13.0, cx);
        let calc_param_b = mk("pi", "pi", 13.0, cx);
        let calc_param_c = mk("y(0) = 1", "", 13.0, cx);

        let nt_n = mk("1729", "1729", 14.0, cx);
        let nt_mod_a = mk("2", "2", 13.0, cx);
        let nt_mod_b = mk("100", "100", 13.0, cx);
        let nt_mod_m = mk("1000000007", "1000000007", 13.0, cx);
        let stats_data = mk("12, 15, 18, 22, 25, 30", "12, 15, 18, 22, 25, 30", 13.5, cx);

        let tri_init =
            solve_triangle_from_6_fields(Some(3.0), Some(4.0), Some(5.0), None, None, None, false);

        Self {
            active_tool: SolverTool::Equation,
            eq_input,
            eq_var,
            eq_result: None,
            eq_worksheet_expr: Some("x^2 - 5*x + 6 = 0".to_owned()),
            tri_a,
            tri_b,
            tri_c,
            tri_ang_a,
            tri_ang_b,
            tri_ang_c,
            tri_result: Some(tri_init),
            mat_size: 2,
            mat_cells,
            mat_last_op: MatrixOp::Det,
            mat_result: None,
            mat_worksheet_expr: Some("det([[2, 1], [1, 2]])".to_owned()),
            unit_category: UnitCategory::Length,
            unit_value,
            unit_from: "m".to_owned(),
            unit_to: "ft".to_owned(),
            calc_mode: CalcWizardMode::Diff,
            calc_expr,
            calc_var,
            calc_param_a,
            calc_param_b,
            calc_param_c,
            calc_result: None,
            calc_worksheet_expr: Some("diff(x^3 * sin(x), x)".to_owned()),
            nt_n,
            nt_profile: None,
            nt_mod_a,
            nt_mod_b,
            nt_mod_m,
            nt_mod_result: None,
            nt_mod_worksheet_expr: Some("modpow(2, 100, 1000000007)".to_owned()),
            stats_data,
            busy: false,
        }
    }

    pub(crate) fn sync_palette(&self, pal: InputPalette, cx: &mut Context<'_, MathrixWorkspace>) {
        let all: [&Entity<ExprInput>; 15] = [
            &self.eq_input,
            &self.eq_var,
            &self.tri_a,
            &self.tri_b,
            &self.tri_c,
            &self.tri_ang_a,
            &self.tri_ang_b,
            &self.tri_ang_c,
            &self.unit_value,
            &self.calc_expr,
            &self.calc_var,
            &self.calc_param_a,
            &self.calc_param_b,
            &self.calc_param_c,
            &self.stats_data,
        ];
        for inp in all {
            inp.update(cx, |i, cx| {
                let ph = i.text().to_owned();
                let _ = ph;
                i.set_palette_only(pal, cx);
            });
        }
        for inp in [&self.nt_n, &self.nt_mod_a, &self.nt_mod_b, &self.nt_mod_m] {
            inp.update(cx, |i, cx| i.set_palette_only(pal, cx));
        }
        for cell in &self.mat_cells {
            cell.update(cx, |i, cx| i.set_palette_only(pal, cx));
        }
    }
}

// ============================================================================
// Pure Testable Solver Engines
// ============================================================================

/// Solves a triangle given any 3 valid values out of `(a, b, c, A°, B°, C°)` (handles all side
/// and angle permutations of `SSS`, `SAS`, `ASA`, `AAS`, and ambiguous 2-solution `SSA`!).
pub(crate) fn solve_triangle_from_6_fields(
    a: Option<f64>,
    b: Option<f64>,
    c: Option<f64>,
    ang_a: Option<f64>,
    ang_b: Option<f64>,
    ang_c: Option<f64>,
    is_tr: bool,
) -> Result<(TriangleKind, Vec<TriangleSolution>, String), String> {
    let count = usize::from(a.is_some())
        + usize::from(b.is_some())
        + usize::from(c.is_some())
        + usize::from(ang_a.is_some())
        + usize::from(ang_b.is_some())
        + usize::from(ang_c.is_some());

    if count < 3 {
        return Err(if is_tr {
            "Lütfen en az 3 geçerli değer girin (en az 1 kenar dahil).".to_owned()
        } else {
            "Please fill in exactly 3 values (including at least 1 side).".to_owned()
        });
    }
    if count > 3 {
        return Err(if is_tr {
            "Lütfen tam olarak 3 değer bırakın (fazla alanları temizleyin).".to_owned()
        } else {
            "Please provide exactly 3 values (clear extra boxes to avoid over-constraining)."
                .to_owned()
        });
    }

    let side_cnt = usize::from(a.is_some()) + usize::from(b.is_some()) + usize::from(c.is_some());
    if side_cnt == 0 {
        return Err(if is_tr {
            "Yalnızca 3 açı (AAA) üçgen boyutunu belirlemez — en az 1 kenar girin.".to_owned()
        } else {
            "Three angles alone (AAA) determine shape only — enter at least 1 side.".to_owned()
        });
    }

    match (a, b, c, ang_a, ang_b, ang_c) {
        // SSS
        (Some(sa), Some(sb), Some(sc), None, None, None) => {
            let sols =
                solve_triangle(TriangleKind::Sss, sa, sb, sc, true).map_err(|e| e.to_string())?;
            let expr = format!("triangle_solve(\"SSS\", {sa}, {sb}, {sc})");
            Ok((TriangleKind::Sss, sols, expr))
        }
        // SAS: (a, b, C), (b, c, A), (c, a, B)
        (Some(sa), Some(sb), None, None, None, Some(dc)) => {
            let sols =
                solve_triangle(TriangleKind::Sas, sa, dc, sb, true).map_err(|e| e.to_string())?;
            let expr = format!("triangle_solve(\"SAS\", {sa}, {dc}, {sb})");
            Ok((TriangleKind::Sas, sols, expr))
        }
        (None, Some(sb), Some(sc), Some(da), None, None) => {
            let raw =
                solve_triangle(TriangleKind::Sas, sb, da, sc, true).map_err(|e| e.to_string())?;
            // Map (a'=b, b'=c, c'=a, A'=B, B'=C, C'=A) -> (a=c', b=a', c=b')
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.c,
                    b: s.a,
                    c: s.b,
                    angle_a: s.angle_c,
                    angle_b: s.angle_a,
                    angle_c: s.angle_b,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"SAS\", {sb}, {da}, {sc})");
            Ok((TriangleKind::Sas, sols, expr))
        }
        (Some(sa), None, Some(sc), None, Some(db), None) => {
            let raw =
                solve_triangle(TriangleKind::Sas, sc, db, sa, true).map_err(|e| e.to_string())?;
            // Map (a'=c, b'=a, c'=b) -> (a=b', b=c', c=a')
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.b,
                    b: s.c,
                    c: s.a,
                    angle_a: s.angle_b,
                    angle_b: s.angle_c,
                    angle_c: s.angle_a,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"SAS\", {sc}, {db}, {sa})");
            Ok((TriangleKind::Sas, sols, expr))
        }
        // ASA: (A, B, c), (B, C, a), (C, A, b)
        (None, None, Some(sc), Some(da), Some(db), None) => {
            let sols =
                solve_triangle(TriangleKind::Asa, da, sc, db, true).map_err(|e| e.to_string())?;
            let expr = format!("triangle_solve(\"ASA\", {da}, {sc}, {db})");
            Ok((TriangleKind::Asa, sols, expr))
        }
        (Some(sa), None, None, None, Some(db), Some(dc)) => {
            let raw =
                solve_triangle(TriangleKind::Asa, db, sa, dc, true).map_err(|e| e.to_string())?;
            // (A'=B, B'=C, c'=a) -> (a=c', b=a', c=b')
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.c,
                    b: s.a,
                    c: s.b,
                    angle_a: s.angle_c,
                    angle_b: s.angle_a,
                    angle_c: s.angle_b,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"ASA\", {db}, {sa}, {dc})");
            Ok((TriangleKind::Asa, sols, expr))
        }
        (None, Some(sb), None, Some(da), None, Some(dc)) => {
            let raw =
                solve_triangle(TriangleKind::Asa, dc, sb, da, true).map_err(|e| e.to_string())?;
            // (A'=C, B'=A, c'=b) -> (a=b', b=c', c=a')
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.b,
                    b: s.c,
                    c: s.a,
                    angle_a: s.angle_b,
                    angle_b: s.angle_c,
                    angle_c: s.angle_a,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"ASA\", {dc}, {sb}, {da})");
            Ok((TriangleKind::Asa, sols, expr))
        }
        // AAS: 2 angles + non-included side (6 permutations -> canonicalize to ASA by computing 3rd angle!)
        (Some(sa), None, None, Some(da), Some(db), None) => {
            let sols =
                solve_triangle(TriangleKind::Aas, da, db, sa, true).map_err(|e| e.to_string())?;
            let expr = format!("triangle_solve(\"AAS\", {da}, {db}, {sa})");
            Ok((TriangleKind::Aas, sols, expr))
        }
        (Some(sa), None, None, Some(da), None, Some(dc)) => {
            let db = 180.0 - da - dc;
            let sols =
                solve_triangle(TriangleKind::Aas, da, db, sa, true).map_err(|e| e.to_string())?;
            let expr = format!("triangle_solve(\"AAS\", {da}, {dc}, {sa})");
            Ok((TriangleKind::Aas, sols, expr))
        }
        (None, Some(sb), None, Some(da), Some(db), None) => {
            let dc = 180.0 - da - db;
            let raw =
                solve_triangle(TriangleKind::Aas, db, dc, sb, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.c,
                    b: s.a,
                    c: s.b,
                    angle_a: s.angle_c,
                    angle_b: s.angle_a,
                    angle_c: s.angle_b,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"AAS\", {db}, {da}, {sb})");
            Ok((TriangleKind::Aas, sols, expr))
        }
        (None, Some(sb), None, None, Some(db), Some(dc)) => {
            let raw =
                solve_triangle(TriangleKind::Aas, db, dc, sb, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.c,
                    b: s.a,
                    c: s.b,
                    angle_a: s.angle_c,
                    angle_b: s.angle_a,
                    angle_c: s.angle_b,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"AAS\", {db}, {dc}, {sb})");
            Ok((TriangleKind::Aas, sols, expr))
        }
        (None, None, Some(sc), Some(da), None, Some(dc)) => {
            let raw =
                solve_triangle(TriangleKind::Aas, dc, da, sc, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.b,
                    b: s.c,
                    c: s.a,
                    angle_a: s.angle_b,
                    angle_b: s.angle_c,
                    angle_c: s.angle_a,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"AAS\", {dc}, {da}, {sc})");
            Ok((TriangleKind::Aas, sols, expr))
        }
        (None, None, Some(sc), None, Some(db), Some(dc)) => {
            let da = 180.0 - db - dc;
            let raw =
                solve_triangle(TriangleKind::Aas, dc, da, sc, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.b,
                    b: s.c,
                    c: s.a,
                    angle_a: s.angle_b,
                    angle_b: s.angle_c,
                    angle_c: s.angle_a,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"AAS\", {dc}, {db}, {sc})");
            Ok((TriangleKind::Aas, sols, expr))
        }
        // SSA (6 permutations — preserves exact 1- or 2-solution ambiguity!)
        (Some(sa), Some(sb), None, Some(da), None, None) => {
            let sols =
                solve_triangle(TriangleKind::Ssa, sa, sb, da, true).map_err(|e| e.to_string())?;
            let expr = format!("triangle_solve(\"SSA\", {sa}, {sb}, {da})");
            Ok((TriangleKind::Ssa, sols, expr))
        }
        (Some(sa), Some(sb), None, None, Some(db), None) => {
            let raw =
                solve_triangle(TriangleKind::Ssa, sb, sa, db, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.b,
                    b: s.a,
                    c: s.c,
                    angle_a: s.angle_b,
                    angle_b: s.angle_a,
                    angle_c: s.angle_c,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"SSA\", {sb}, {sa}, {db})");
            Ok((TriangleKind::Ssa, sols, expr))
        }
        (None, Some(sb), Some(sc), None, Some(db), None) => {
            let raw =
                solve_triangle(TriangleKind::Ssa, sb, sc, db, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.c,
                    b: s.a,
                    c: s.b,
                    angle_a: s.angle_c,
                    angle_b: s.angle_a,
                    angle_c: s.angle_b,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"SSA\", {sb}, {sc}, {db})");
            Ok((TriangleKind::Ssa, sols, expr))
        }
        (None, Some(sb), Some(sc), None, None, Some(dc)) => {
            let raw =
                solve_triangle(TriangleKind::Ssa, sc, sb, dc, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.c,
                    b: s.b,
                    c: s.a,
                    angle_a: s.angle_c,
                    angle_b: s.angle_b,
                    angle_c: s.angle_a,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"SSA\", {sc}, {sb}, {dc})");
            Ok((TriangleKind::Ssa, sols, expr))
        }
        (Some(sa), None, Some(sc), Some(da), None, None) => {
            let raw =
                solve_triangle(TriangleKind::Ssa, sa, sc, da, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.a,
                    b: s.c,
                    c: s.b,
                    angle_a: s.angle_a,
                    angle_b: s.angle_c,
                    angle_c: s.angle_b,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"SSA\", {sa}, {sc}, {da})");
            Ok((TriangleKind::Ssa, sols, expr))
        }
        (Some(sa), None, Some(sc), None, None, Some(dc)) => {
            let raw =
                solve_triangle(TriangleKind::Ssa, sc, sa, dc, true).map_err(|e| e.to_string())?;
            let sols = raw
                .into_iter()
                .map(|s| TriangleSolution {
                    a: s.b,
                    b: s.c,
                    c: s.a,
                    angle_a: s.angle_b,
                    angle_b: s.angle_c,
                    angle_c: s.angle_a,
                    ..s
                })
                .collect();
            let expr = format!("triangle_solve(\"SSA\", {sc}, {sa}, {dc})");
            Ok((TriangleKind::Ssa, sols, expr))
        }
        _ => Err(if is_tr {
            "Geçersiz üçgen kombinasyonu.".to_owned()
        } else {
            "Invalid triangle input combination.".to_owned()
        }),
    }
}

/// Classifies a solved triangle by angles (Right / Acute / Obtuse) and sides (Equilateral /
/// Isosceles / Scalene).
pub(crate) fn classify_triangle_type(sol: &TriangleSolution, is_tr: bool) -> String {
    let max_ang = sol.angle_a.max(sol.angle_b).max(sol.angle_c);
    let ang_kind = if (max_ang - PI * 0.5).abs() < 1e-4 {
        if is_tr { "Dik" } else { "Right" }
    } else if max_ang > PI * 0.5 {
        if is_tr { "Geniş Açılı" } else { "Obtuse" }
    } else if is_tr {
        "Dar Açılı"
    } else {
        "Acute"
    };
    let eq_ab = (sol.a - sol.b).abs() <= 1e-6 * sol.a.max(1.0);
    let eq_bc = (sol.b - sol.c).abs() <= 1e-6 * sol.b.max(1.0);
    let eq_ac = (sol.a - sol.c).abs() <= 1e-6 * sol.a.max(1.0);
    let side_kind = if eq_ab && eq_bc {
        if is_tr { "Eşkenar" } else { "Equilateral" }
    } else if eq_ab || eq_bc || eq_ac {
        if is_tr { "İkizkenar" } else { "Isosceles" }
    } else if is_tr {
        "Çeşitkenar"
    } else {
        "Scalene"
    };
    if is_tr {
        format!("{ang_kind} · {side_kind} Üçgen")
    } else {
        format!("{ang_kind} · {side_kind} Triangle")
    }
}

/// Converts a numeric string from `from_unit` to `to_unit`, returning exact rational/`π` form plus
/// high-precision decimal.
pub(crate) fn convert_units_live(
    val_str: &str,
    from_unit: &str,
    to_unit: &str,
) -> Result<UnitConversionOutput, String> {
    let trimmed = val_str.trim().replace(',', ".");
    if trimmed.is_empty() {
        return Err("Enter a value to convert.".to_owned());
    }
    let val_f64: f64 = trimmed
        .parse()
        .map_err(|_| format!("Invalid number `{trimmed}`"))?;
    let dec = convert_f64(val_f64, from_unit, to_unit).map_err(|e| e.to_string())?;
    let exact_code = if let Ok(rat) = Rational::from_decimal_str(&trimmed) {
        match convert_rational(&rat, from_unit, to_unit) {
            Ok(cv) => format_converted_exact(&cv),
            Err(_) => format_clean_f64(dec),
        }
    } else {
        format_clean_f64(dec)
    };
    let worksheet_expr = format!("convert({trimmed}, \"{from_unit}\", \"{to_unit}\")");
    Ok(UnitConversionOutput {
        exact_code,
        decimal_display: format!("{} {to_unit}", format_clean_f64(dec)),
        worksheet_expr,
    })
}

fn format_converted_exact(cv: &ConvertedValue) -> String {
    let base = cv.coeff.to_string();
    match cv.pi_pow {
        0 => base,
        1 => {
            if base == "1" {
                "pi".to_owned()
            } else if base == "-1" {
                "-pi".to_owned()
            } else if let Some((n, d)) = base.split_once('/') {
                if n == "1" {
                    format!("pi/{d}")
                } else {
                    format!("({n}*pi)/{d}")
                }
            } else {
                format!("{base}*pi")
            }
        }
        -1 => format!("({base})/pi"),
        p if p > 1 => format!("({base})*pi^{p}"),
        p => format!("({base})/pi^{}", p.unsigned_abs()),
    }
}

/// Builds a canonical MathRix matrix call string like `det([[2, 1], [1, 2]])`.
pub(crate) fn build_matrix_expression(size: usize, cells: &[String], op: MatrixOp) -> String {
    let n = size.clamp(2, 4);
    let mut rows = Vec::with_capacity(n);
    for r in 0..n {
        let mut row = Vec::with_capacity(n);
        for c in 0..n {
            let raw = cells.get(r * 4 + c).map_or("0", String::as_str).trim();
            row.push(if raw.is_empty() { "0" } else { raw });
        }
        rows.push(format!("[{}]", row.join(", ")));
    }
    format!("{}([{}])", op.fn_name(), rows.join(", "))
}

/// Computes descriptive statistics for a comma/semicolon/whitespace-separated numeric list.
pub(crate) fn compute_data_stats(raw: &str, is_tr: bool) -> Result<StatsSummary, String> {
    let nums: Vec<f64> = raw
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|tok| {
            tok.parse::<f64>().map_err(|_| {
                if is_tr {
                    format!("Geçersiz sayı: `{tok}`")
                } else {
                    format!("Invalid number: `{tok}`")
                }
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if nums.is_empty() {
        return Err(if is_tr {
            "Virgülle ayrılmış en az 1 sayı girin.".to_owned()
        } else {
            "Enter at least 1 comma-separated number.".to_owned()
        });
    }
    let count = nums.len();
    let sum: f64 = nums.iter().sum();
    let mean = sum / (count as f64);
    let mut sorted = nums.clone();
    sorted.sort_by(f64::total_cmp);
    let median = if count % 2 == 1 {
        sorted[count / 2]
    } else {
        f64::midpoint(sorted[count / 2 - 1], sorted[count / 2])
    };
    let variance = if count > 1 {
        nums.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / ((count - 1) as f64)
    } else {
        0.0
    };
    let stddev = variance.sqrt();
    let min = sorted[0];
    let max = sorted[count - 1];
    let list_str = nums
        .iter()
        .map(|v| format_clean_f64(*v))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(StatsSummary {
        count,
        mean,
        median,
        variance,
        stddev,
        min,
        max,
        worksheet_expr: format!("stddev([{list_str}])"),
    })
}

fn parse_opt_f64(raw: &str) -> Result<Option<f64>, String> {
    let t = raw.trim().replace(',', ".");
    if t.is_empty() {
        return Ok(None);
    }
    let v: f64 = t.parse().map_err(|_| format!("Invalid number `{t}`"))?;
    if !v.is_finite() || v <= 0.0 {
        return Err(format!("Value `{t}` must be positive and finite."));
    }
    Ok(Some(v))
}

fn format_clean_f64(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e12 {
        return format!("{}", v.round() as i64);
    }
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

// ============================================================================
// Workspace Actions & GPUI Rendering for `Solvers / Çözücüler`
// ============================================================================

impl MathrixWorkspace {
    pub(crate) fn open_solver_tool(&mut self, tool: SolverTool, cx: &mut Context<'_, Self>) {
        self.solvers.active_tool = tool;
        self.active_page = crate::workspace::AppPage::Solvers;
        cx.notify();
    }

    pub(crate) fn run_solver_equation(&mut self, cx: &mut Context<'_, Self>) {
        let eq = self.solvers.eq_input.read(cx).text().trim().to_owned();
        let var = {
            let v = self.solvers.eq_var.read(cx).text().trim().to_owned();
            if v.is_empty() { "x".to_owned() } else { v }
        };
        if eq.is_empty() {
            return;
        }
        self.solvers.eq_worksheet_expr = Some(eq.clone());
        let opts = self.solver_eval_opts();
        let body = RequestBody::Solve {
            input: eq,
            var,
            opts,
        };
        self.dispatch_solver_worker(SolverTool::Equation, body, cx);
    }

    pub(crate) fn run_solver_triangle(&mut self, cx: &mut Context<'_, Self>) {
        let is_tr = self.lang == LangDto::Tr;
        let parsed = (|| -> Result<_, String> {
            let a = parse_opt_f64(self.solvers.tri_a.read(cx).text())?;
            let b = parse_opt_f64(self.solvers.tri_b.read(cx).text())?;
            let c = parse_opt_f64(self.solvers.tri_c.read(cx).text())?;
            let da = parse_opt_f64(self.solvers.tri_ang_a.read(cx).text())?;
            let db = parse_opt_f64(self.solvers.tri_ang_b.read(cx).text())?;
            let dc = parse_opt_f64(self.solvers.tri_ang_c.read(cx).text())?;
            solve_triangle_from_6_fields(a, b, c, da, db, dc, is_tr)
        })();
        self.solvers.tri_result = Some(parsed);
        cx.notify();
    }

    pub(crate) fn apply_triangle_preset(
        &mut self,
        vals: [&str; 6],
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let fields = [
            self.solvers.tri_a.clone(),
            self.solvers.tri_b.clone(),
            self.solvers.tri_c.clone(),
            self.solvers.tri_ang_a.clone(),
            self.solvers.tri_ang_b.clone(),
            self.solvers.tri_ang_c.clone(),
        ];
        for (inp, val) in fields.into_iter().zip(vals) {
            inp.update(cx, |i, cx| i.set_text(val, window, cx));
        }
        self.run_solver_triangle(cx);
    }

    pub(crate) fn apply_matrix_preset(
        &mut self,
        size: usize,
        entries: &[&str],
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.solvers.mat_size = size.clamp(2, 4);
        for r in 0..4 {
            for c in 0..4 {
                let val = if r < size && c < size {
                    entries.get(r * size + c).copied().unwrap_or("0")
                } else {
                    "0"
                };
                self.solvers.mat_cells[r * 4 + c].update(cx, |i, cx| i.set_text(val, window, cx));
            }
        }
        self.run_solver_matrix(self.solvers.mat_last_op, cx);
    }

    pub(crate) fn run_solver_matrix(&mut self, op: MatrixOp, cx: &mut Context<'_, Self>) {
        self.solvers.mat_last_op = op;
        let cells: Vec<String> = self
            .solvers
            .mat_cells
            .iter()
            .map(|e| e.read(cx).text().to_owned())
            .collect();
        let expr = build_matrix_expression(self.solvers.mat_size, &cells, op);
        self.solvers.mat_worksheet_expr = Some(expr.clone());
        let body = RequestBody::Eval {
            input: expr,
            opts: self.solver_eval_opts(),
        };
        self.dispatch_solver_worker(SolverTool::Matrix, body, cx);
    }

    pub(crate) fn run_solver_calculus(&mut self, cx: &mut Context<'_, Self>) {
        let expr = self.solvers.calc_expr.read(cx).text().trim().to_owned();
        if expr.is_empty() {
            return;
        }
        let var = {
            let v = self.solvers.calc_var.read(cx).text().trim().to_owned();
            if v.is_empty() { "x".to_owned() } else { v }
        };
        let pa = self.solvers.calc_param_a.read(cx).text().trim().to_owned();
        let pb = self.solvers.calc_param_b.read(cx).text().trim().to_owned();
        let pc = self.solvers.calc_param_c.read(cx).text().trim().to_owned();

        let code = match self.solvers.calc_mode {
            CalcWizardMode::Diff => format!("diff({expr}, {var})"),
            CalcWizardMode::IndefInt => format!("integrate({expr}, {var})"),
            CalcWizardMode::DefInt => {
                let lo = if pa.is_empty() { "0" } else { &pa };
                let hi = if pb.is_empty() { "1" } else { &pb };
                format!("integrate({expr}, {var}, {lo}, {hi})")
            }
            CalcWizardMode::Limit => {
                let pt = if pa.is_empty() { "0" } else { &pa };
                if pb.is_empty() {
                    format!("limit({expr}, {var}, {pt})")
                } else {
                    format!("limit({expr}, {var}, {pt}, {pb})")
                }
            }
            CalcWizardMode::Dsolve => {
                if pc.is_empty() {
                    format!("dsolve({expr}, y, {var})")
                } else {
                    format!("dsolve({expr}, y, {var}, {pc})")
                }
            }
            CalcWizardMode::Rk45 => {
                let x0 = if pa.is_empty() { "0" } else { &pa };
                let y0 = if pb.is_empty() { "1" } else { &pb };
                let x1 = if pc.is_empty() { "2" } else { &pc };
                format!("rk45({expr}, {var}, y, {x0}, {y0}, {x1})")
            }
        };
        self.solvers.calc_worksheet_expr = Some(code.clone());
        let body = RequestBody::Eval {
            input: code,
            opts: self.solver_eval_opts(),
        };
        self.dispatch_solver_worker(SolverTool::CalculusOde, body, cx);
    }

    pub(crate) fn run_solver_nt_profile(&mut self, cx: &mut Context<'_, Self>) {
        let n_str = self.solvers.nt_n.read(cx).text().trim().to_owned();
        if n_str.is_empty() {
            return;
        }
        let bridge = self.bridge.clone();
        let opts = self.solver_eval_opts();
        self.solvers.busy = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let cancel = Arc::new(AtomicBool::new(false));
            let res: Result<IntegerProfile, String> = cx
                .background_executor()
                .spawn(async move {
                    let run_one = |cmd: String| -> String {
                        let resp = bridge.run_blocking(
                            RequestBody::Eval {
                                input: cmd,
                                opts: opts.clone(),
                            },
                            &cancel,
                        );
                        match resp.result {
                            Ok(dto) => {
                                if dto.exact_unicode.is_empty() {
                                    dto.exact_code
                                } else {
                                    dto.exact_unicode
                                }
                            }
                            Err(e) => format!("err: {}", e.message),
                        }
                    };
                    let is_prime = run_one(format!("isprime({n_str})"));
                    let factors = run_one(format!("factor({n_str})"));
                    let totient = run_one(format!("totient({n_str})"));
                    let divisors = run_one(format!("divisors({n_str})"));
                    Ok(IntegerProfile {
                        n_str,
                        is_prime,
                        factors,
                        totient,
                        divisors,
                    })
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.solvers.busy = false;
                this.solvers.nt_profile = Some(res);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn run_solver_nt_mod(&mut self, op: &'static str, cx: &mut Context<'_, Self>) {
        let a = self.solvers.nt_mod_a.read(cx).text().trim().to_owned();
        let b = self.solvers.nt_mod_b.read(cx).text().trim().to_owned();
        let m = self.solvers.nt_mod_m.read(cx).text().trim().to_owned();
        let code = match op {
            "modpow" => format!("modpow({a}, {b}, {m})"),
            "modinv" => format!("modinv({a}, {m})"),
            "gcd" => format!("gcd({a}, {b})"),
            "lcm" => format!("lcm({a}, {b})"),
            _ => return,
        };
        self.solvers.nt_mod_worksheet_expr = Some(code.clone());
        let body = RequestBody::Eval {
            input: code,
            opts: self.solver_eval_opts(),
        };
        self.dispatch_solver_worker(SolverTool::NumberStats, body, cx);
    }

    fn dispatch_solver_worker(
        &mut self,
        tool: SolverTool,
        body: RequestBody,
        cx: &mut Context<'_, Self>,
    ) {
        let bridge = self.bridge.clone();
        self.solvers.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let cancel = Arc::new(AtomicBool::new(false));
            let resp = cx
                .background_executor()
                .spawn(async move { bridge.run_blocking(body, &cancel) })
                .await;
            let mapped = resp.result.map_err(|e| e.message);
            let _ = this.update(cx, |this, cx| {
                this.solvers.busy = false;
                match tool {
                    SolverTool::Equation => this.solvers.eq_result = Some(mapped),
                    SolverTool::Matrix => this.solvers.mat_result = Some(mapped),
                    SolverTool::CalculusOde => this.solvers.calc_result = Some(mapped),
                    SolverTool::NumberStats => this.solvers.nt_mod_result = Some(mapped),
                    SolverTool::Triangle | SolverTool::Units => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn solver_eval_opts(&self) -> EvalOpts {
        EvalOpts {
            angle: self.angle,
            domain: self.domain,
            digits: self.doc_digits.clamp(1, 10_000),
            goal: GoalDto::Auto,
            steps: StepLevelDto::Student,
            lang: self.lang,
        }
    }

    pub(crate) fn send_expr_to_worksheet(
        &mut self,
        expr: &str,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        if expr.trim().is_empty() {
            return;
        }
        self.active_page = crate::workspace::AppPage::Worksheet;
        self.submit_expression(expr, window, cx);
    }

    /// Renders the full `Solvers / Çözücüler` studio page (`236 px` left tool sidebar + spacious
    /// interactive form & live 2D `STIX Two Math` result card).
    pub(crate) fn render_solvers_page(
        &self,
        theme: &Theme,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let active = self.solvers.active_tool;

        div()
            .flex_1()
            .w_full()
            .min_h(px(0.0))
            .flex()
            .flex_row()
            // Left 236 px tool selector sidebar
            .child(
                div()
                    .w(px(236.0))
                    .flex_shrink_0()
                    .h_full()
                    .bg(to_gpui(c.sidebar))
                    .border_r_1()
                    .border_color(to_gpui(c.border))
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .px(px(6.0))
                            .pb(px(4.0))
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(to_gpui(c.muted))
                            .child(if is_tr {
                                "ETKİLEŞİMLİ ÇÖZÜCÜLER"
                            } else {
                                "INTERACTIVE SOLVERS"
                            }),
                    )
                    .children(SolverTool::ALL.into_iter().enumerate().map(|(idx, tool)| {
                        let sel = tool == active;
                        div()
                            .id(("solver-tool-tab", idx))
                            .cursor_pointer()
                            .px(px(11.0))
                            .py(px(9.0))
                            .rounded(px(10.0))
                            .bg(to_gpui(if sel {
                                theme.math.exact_badge
                            } else {
                                c.card
                            }))
                            .border_1()
                            .border_color(to_gpui(if sel {
                                c.primary.with_alpha(0.45)
                            } else {
                                c.border
                            }))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.solvers.active_tool = tool;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(if sel {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(to_gpui(if sel {
                                        theme.math.exact
                                    } else {
                                        c.text
                                    }))
                                    .child(tool.label(is_tr)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(to_gpui(c.muted))
                                    .child(tool.subtitle(is_tr)),
                            )
                    })),
            )
            // Right spacious scrollable form + live result stage
            .child(
                div()
                    .id("solvers-stage-scroll")
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_y_scroll()
                    .bg(to_gpui(c.canvas))
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .px(px(28.0))
                            .py(px(24.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(860.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(16.0))
                                    .child(match active {
                                        SolverTool::Equation => {
                                            self.render_solver_equation(theme, cx)
                                        }
                                        SolverTool::Triangle => {
                                            self.render_solver_triangle(theme, cx)
                                        }
                                        SolverTool::Matrix => self.render_solver_matrix(theme, cx),
                                        SolverTool::Units => self.render_solver_units(theme, cx),
                                        SolverTool::CalculusOde => {
                                            self.render_solver_calculus(theme, cx)
                                        }
                                        SolverTool::NumberStats => {
                                            self.render_solver_number_stats(theme, cx)
                                        }
                                    }),
                            ),
                    ),
            )
    }

    fn render_solver_equation(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let presets = [
            "x^2 - 5*x + 6 = 0",
            "sqrt(x + 3) = x - 3",
            "abs(2*x - 1) = 5",
            "x^2 + 4*x + 13 = 0",
        ];

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(solver_section_header(
                if is_tr {
                    "Denklem Çözücü"
                } else {
                    "Equation Solver"
                },
                if is_tr {
                    "Doğrusal, ikinci derece, köklü, rasyonel ve mutlak değerli denklemleri yabancı kök doğrulamasıyla tam çözer."
                } else {
                    "Solves linear, quadratic, radical, rational, and absolute-value equations with exact roots and extraneous-root checks."
                },
                theme,
            ))
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(10.0))
                            .child(labeled_field(
                                if is_tr { "Denklem" } else { "Equation" },
                                self.solvers.eq_input.clone(),
                                true,
                                theme,
                            ))
                            .child(
                                div()
                                    .w(px(90.0))
                                    .flex_shrink_0()
                                    .child(labeled_field(
                                        if is_tr { "Değişken" } else { "Variable" },
                                        self.solvers.eq_var.clone(),
                                        false,
                                        theme,
                                    )),
                            )
                            .child(primary_btn(
                                "solver-eq-run",
                                if is_tr { "Çöz" } else { "Solve" },
                                theme,
                                cx.listener(|this, _, _, cx| this.run_solver_equation(cx)),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_gpui(c.muted))
                                    .child(if is_tr { "Örnekler:" } else { "Examples:" }),
                            )
                            .children(presets.into_iter().enumerate().map(|(idx, ex)| {
                                div()
                                    .id(("solver-eq-preset", idx))
                                    .cursor_pointer()
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(to_gpui(c.bg))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .font_family(CODE_FONT_FAMILY)
                                    .text_size(px(11.5))
                                    .text_color(to_gpui(c.text))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.solvers
                                            .eq_input
                                            .update(cx, |i, cx| i.set_text(ex, window, cx));
                                        this.run_solver_equation(cx);
                                    }))
                                    .child(ex)
                            })),
                    ),
            )
            .child(self.render_worker_result_card(
                self.solvers.eq_result.as_ref(),
                self.solvers.eq_worksheet_expr.as_deref(),
                "solver-eq-send",
                theme,
                cx,
            ))
    }

    fn render_solver_triangle(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let presets: [(&str, [&str; 6]); 5] = [
            (
                if is_tr {
                    "3-4-5 Dik (SSS)"
                } else {
                    "3-4-5 Right (SSS)"
                },
                ["3", "4", "5", "", "", ""],
            ),
            ("SAS (a=5, b=7, C=60°)", ["5", "7", "", "", "", "60"]),
            ("ASA (A=45°, B=60°, c=10)", ["", "", "10", "45", "60", ""]),
            ("AAS (A=30°, B=60°, a=5)", ["5", "", "", "30", "60", ""]),
            (
                if is_tr {
                    "SSA · 2 Çözüm!"
                } else {
                    "SSA · 2 Solutions!"
                },
                ["7", "10", "", "30", "", ""],
            ),
        ];

        let primary_sol = self
            .solvers
            .tri_result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|(_, sols, _)| sols.first().copied());

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(solver_section_header(
                if is_tr {
                    "Üçgen Çözücü"
                } else {
                    "Triangle Solver"
                },
                if is_tr {
                    "Herhangi 3 geçerli kenar/açı değerini doldurun (SSS, SAS, ASA, AAS, SSA). Kalan kenarlar, açılar, Alan, Çevre, iç/çevrel yarıçaplar ve SSA'da 2 çözüm anında hesaplanır."
                } else {
                    "Fill in any 3 valid sides/angles (SSS, SAS, ASA, AAS, SSA). Computes all remaining sides, angles, Area, Perimeter, inradius r, circumradius R, and both ambiguous SSA solutions."
                },
                theme,
            ))
            // Form card: Left live triangle schematic + Right 6 labeled inputs
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(20.0))
                            // Crisp live geometric triangle diagram (`A, B, C` vertices & `a, b, c` sides)
                            .child(render_triangle_diagram(primary_sol, theme))
                            // 6 clearly labeled inputs: Sides (a, b, c) + Angles (A°, B°, C°)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(labeled_field(
                                                if is_tr { "Kenar a" } else { "Side a" },
                                                self.solvers.tri_a.clone(),
                                                true,
                                                theme,
                                            ))
                                            .child(labeled_field(
                                                if is_tr { "Kenar b" } else { "Side b" },
                                                self.solvers.tri_b.clone(),
                                                true,
                                                theme,
                                            ))
                                            .child(labeled_field(
                                                if is_tr { "Kenar c" } else { "Side c" },
                                                self.solvers.tri_c.clone(),
                                                true,
                                                theme,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(labeled_field(
                                                if is_tr { "Açı A (°)" } else { "Angle A (°)" },
                                                self.solvers.tri_ang_a.clone(),
                                                true,
                                                theme,
                                            ))
                                            .child(labeled_field(
                                                if is_tr { "Açı B (°)" } else { "Angle B (°)" },
                                                self.solvers.tri_ang_b.clone(),
                                                true,
                                                theme,
                                            ))
                                            .child(labeled_field(
                                                if is_tr { "Açı C (°)" } else { "Angle C (°)" },
                                                self.solvers.tri_ang_c.clone(),
                                                true,
                                                theme,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(primary_btn(
                                                "solver-tri-run",
                                                if is_tr {
                                                    "Üçgeni Çöz"
                                                } else {
                                                    "Solve Triangle"
                                                },
                                                theme,
                                                cx.listener(|this, _, _, cx| {
                                                    this.run_solver_triangle(cx);
                                                }),
                                            ))
                                            .child(secondary_btn(
                                                "solver-tri-clear",
                                                if is_tr { "Temizle" } else { "Clear" },
                                                theme,
                                                cx.listener(|this, _, window, cx| {
                                                    for inp in [
                                                        this.solvers.tri_a.clone(),
                                                        this.solvers.tri_b.clone(),
                                                        this.solvers.tri_c.clone(),
                                                        this.solvers.tri_ang_a.clone(),
                                                        this.solvers.tri_ang_b.clone(),
                                                        this.solvers.tri_ang_c.clone(),
                                                    ] {
                                                        inp.update(cx, |i, cx| i.clear(window, cx));
                                                    }
                                                    this.solvers.tri_result = None;
                                                    cx.notify();
                                                }),
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .children(presets.into_iter().enumerate().map(|(idx, (lbl, vals))| {
                                div()
                                    .id(("solver-tri-preset", idx))
                                    .cursor_pointer()
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(to_gpui(c.bg))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .text_size(px(11.5))
                                    .text_color(to_gpui(c.text))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_triangle_preset(vals, window, cx);
                                    }))
                                    .child(lbl)
                            })),
                    ),
            )
            // Solutions display (supports 1 or 2 SSA solutions in separate clean cards!)
            .when_some(self.solvers.tri_result.as_ref(), |col, res| match res {
                Ok((kind, sols, ws_expr)) => {
                    let ws_owned = ws_expr.clone();
                    col.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.muted))
                                            .child({
                                                let mode_code = format!("{kind:?}").to_uppercase();
                                                if sols.len() == 2 {
                                                    if is_tr {
                                                        format!("Mod: {mode_code} · Belirsiz SSA — 2 Geçerli Üçgen Bulundu")
                                                    } else {
                                                        format!("Mode: {mode_code} · Ambiguous SSA — 2 Valid Triangles Found")
                                                    }
                                                } else if is_tr {
                                                    format!("Mod: {mode_code} · Tekil Çözüm")
                                                } else {
                                                    format!("Mode: {mode_code} · Unique Solution")
                                                }
                                            }),
                                    )
                                    .child(secondary_btn(
                                        "solver-tri-send",
                                        if is_tr {
                                            "Deftere Gönder"
                                        } else {
                                            "Send to Worksheet"
                                        },
                                        theme,
                                        cx.listener(move |this, _, window, cx| {
                                            this.send_expr_to_worksheet(&ws_owned, window, cx);
                                        }),
                                    )),
                            )
                            .children(sols.iter().enumerate().map(|(s_idx, sol)| {
                                let title = if sols.len() > 1 {
                                    if is_tr {
                                        format!("Çözüm #{} · {}", s_idx + 1, classify_triangle_type(sol, true))
                                    } else {
                                        format!("Solution #{} · {}", s_idx + 1, classify_triangle_type(sol, false))
                                    }
                                } else {
                                    classify_triangle_type(sol, is_tr)
                                };
                                let deg = |rad: f64| rad * 180.0 / PI;
                                div()
                                    .w_full()
                                    .p(px(16.0))
                                    .rounded(px(theme.radii.card))
                                    .bg(to_gpui(c.card))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .shadow(card_shadow(theme))
                                    .flex()
                                    .flex_col()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.text))
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(metric_tile("a", format_clean_f64(sol.a), theme))
                                            .child(metric_tile("b", format_clean_f64(sol.b), theme))
                                            .child(metric_tile("c", format_clean_f64(sol.c), theme))
                                            .child(metric_tile(
                                                "A",
                                                format!("{}°", format_clean_f64(deg(sol.angle_a))),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                "B",
                                                format!("{}°", format_clean_f64(deg(sol.angle_b))),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                "C",
                                                format!("{}°", format_clean_f64(deg(sol.angle_c))),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                if is_tr { "Alan" } else { "Area" },
                                                format_clean_f64(sol.area),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                if is_tr { "Çevre" } else { "Perimeter" },
                                                format_clean_f64(sol.perimeter),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                if is_tr { "İç Teğet r" } else { "Inradius r" },
                                                format_clean_f64(sol.inradius),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                if is_tr { "Çevrel R" } else { "Circumradius R" },
                                                format_clean_f64(sol.circumradius),
                                                theme,
                                            )),
                                    )
                            })),
                    )
                }
                Err(msg) => col.child(error_banner(msg, theme)),
            })
    }

    fn render_solver_matrix(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let n = self.solvers.mat_size.clamp(2, 4);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(solver_section_header(
                if is_tr {
                    "Matris Hesaplayıcı"
                } else {
                    "Matrix Calculator"
                },
                if is_tr {
                    "Boyutu seçin, hücrelere doğrudan sayıları yazın ve tek tıkla tam determinant, ters, RREF, özdeğer veya LU/QR/SVD ayrışımı alın."
                } else {
                    "Pick matrix dimensions, type entries directly into the grid, and compute exact determinant, inverse, RREF, eigenvalues, or LU/QR/SVD in one click."
                },
                theme,
            ))
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    // Dimension switcher + Presets
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .children([2usize, 3, 4].into_iter().map(|sz| {
                                        let active = sz == n;
                                        div()
                                            .id(("mat-dim", sz))
                                            .cursor_pointer()
                                            .px(px(11.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .bg(to_gpui(if active {
                                                c.chip_primary_bg
                                            } else {
                                                c.bg
                                            }))
                                            .border_1()
                                            .border_color(to_gpui(if active {
                                                c.chip_primary_bg
                                            } else {
                                                c.border
                                            }))
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(if active {
                                                c.chip_primary_text
                                            } else {
                                                c.text
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.solvers.mat_size = sz;
                                                cx.notify();
                                            }))
                                            .child(format!("{sz}×{sz}"))
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(secondary_btn(
                                        "mat-pre-id",
                                        if is_tr { "Birim" } else { "Identity" },
                                        theme,
                                        cx.listener(|this, _, window, cx| {
                                            let sz = this.solvers.mat_size;
                                            let mut vals = Vec::with_capacity(sz * sz);
                                            for r in 0..sz {
                                                for col in 0..sz {
                                                    vals.push(if r == col { "1" } else { "0" });
                                                }
                                            }
                                            this.apply_matrix_preset(sz, &vals, window, cx);
                                        }),
                                    ))
                                    .child(secondary_btn(
                                        "mat-pre-hilb",
                                        "Hilbert",
                                        theme,
                                        cx.listener(|this, _, window, cx| {
                                            let sz = this.solvers.mat_size;
                                            let raw: Vec<String> = (0..sz)
                                                .flat_map(|r| {
                                                    (0..sz).map(move |col| {
                                                        format!("1/{}", r + col + 1)
                                                    })
                                                })
                                                .collect();
                                            let refs: Vec<&str> =
                                                raw.iter().map(String::as_str).collect();
                                            this.apply_matrix_preset(sz, &refs, window, cx);
                                        }),
                                    ))
                                    .child(secondary_btn(
                                        "mat-pre-sym",
                                        if is_tr { "Simetrik" } else { "Symmetric" },
                                        theme,
                                        cx.listener(|this, _, window, cx| {
                                            this.apply_matrix_preset(
                                                3,
                                                &["4", "1", "2", "1", "3", "0", "2", "0", "5"],
                                                window,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(secondary_btn(
                                        "mat-pre-rot",
                                        if is_tr { "Dönme 45°" } else { "Rotation" },
                                        theme,
                                        cx.listener(|this, _, window, cx| {
                                            this.apply_matrix_preset(
                                                2,
                                                &[
                                                    "sqrt(2)/2",
                                                    "-sqrt(2)/2",
                                                    "sqrt(2)/2",
                                                    "sqrt(2)/2",
                                                ],
                                                window,
                                                cx,
                                            );
                                        }),
                                    )),
                            ),
                    )
                    // Editable n×n matrix grid
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .children((0..n).map(|r| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .children((0..n).map(|col_idx| {
                                        div()
                                            .w(px(110.0))
                                            .child(self.solvers.mat_cells[r * 4 + col_idx].clone())
                                    }))
                            })),
                    )
                    // 10 One-click matrix operations
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(7.0))
                            .children(MatrixOp::ALL.into_iter().enumerate().map(|(idx, op)| {
                                let active = op == self.solvers.mat_last_op;
                                div()
                                    .id(("mat-op-btn", idx))
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .bg(to_gpui(if active {
                                        c.chip_primary_bg
                                    } else {
                                        c.bg
                                    }))
                                    .border_1()
                                    .border_color(to_gpui(if active {
                                        c.chip_primary_bg
                                    } else {
                                        c.border
                                    }))
                                    .font_family(MATH_FONT_FAMILY)
                                    .text_size(px(13.0))
                                    .text_color(to_gpui(if active {
                                        c.chip_primary_text
                                    } else {
                                        c.text
                                    }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_solver_matrix(op, cx);
                                    }))
                                    .child(op.button_label())
                            })),
                    ),
            )
            .child(self.render_worker_result_card(
                self.solvers.mat_result.as_ref(),
                self.solvers.mat_worksheet_expr.as_deref(),
                "solver-mat-send",
                theme,
                cx,
            ))
    }

    fn render_solver_units(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let cat = self.solvers.unit_category;
        let units = cat.units();
        let val_str = self.solvers.unit_value.read(cx).text().to_owned();
        let live = convert_units_live(&val_str, &self.solvers.unit_from, &self.solvers.unit_to);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(solver_section_header(
                if is_tr {
                    "Birim Dönüştürücü"
                } else {
                    "Unit Converter"
                },
                if is_tr {
                    "10 fiziksel kategori · 2019 tam SI tanımları, rasyonel/π tam dönüşüm ve boyut analizi."
                } else {
                    "10 physical categories · exact 2019 SI definitions, rational/π exact conversion, and dimensional safety."
                },
                theme,
            ))
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    // 10 Category pills
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(UnitCategory::ALL.into_iter().enumerate().map(|(idx, uc)| {
                                let sel = uc == cat;
                                div()
                                    .id(("unit-cat", idx))
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded_full()
                                    .bg(to_gpui(if sel {
                                        c.chip_primary_bg
                                    } else {
                                        c.bg
                                    }))
                                    .border_1()
                                    .border_color(to_gpui(if sel {
                                        c.chip_primary_bg
                                    } else {
                                        c.border
                                    }))
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(to_gpui(if sel {
                                        c.chip_primary_text
                                    } else {
                                        c.text
                                    }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.solvers.unit_category = uc;
                                        let (df, dt) = uc.default_pair();
                                        df.clone_into(&mut this.solvers.unit_from);
                                        dt.clone_into(&mut this.solvers.unit_to);
                                        cx.notify();
                                    }))
                                    .child(uc.label(is_tr))
                            })),
                    )
                    // Value input + Swap button
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(10.0))
                            .child(labeled_field(
                                if is_tr { "Değer" } else { "Value" },
                                self.solvers.unit_value.clone(),
                                true,
                                theme,
                            ))
                            .child(primary_btn(
                                "unit-swap-btn",
                                "⇄ Swap",
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    std::mem::swap(
                                        &mut this.solvers.unit_from,
                                        &mut this.solvers.unit_to,
                                    );
                                    cx.notify();
                                }),
                            )),
                    )
                    // From / To clickable unit pill grids
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .gap(px(16.0))
                            .child(unit_pill_column(
                                if is_tr { "Kaynak Birim" } else { "From Unit" },
                                "unit-from",
                                units,
                                &self.solvers.unit_from,
                                true,
                                theme,
                                cx,
                            ))
                            .child(unit_pill_column(
                                if is_tr { "Hedef Birim" } else { "To Unit" },
                                "unit-to",
                                units,
                                &self.solvers.unit_to,
                                false,
                                theme,
                                cx,
                            )),
                    ),
            )
            // Live conversion result card
            .child(match live {
                Ok(out) => {
                    let exact_box = self.math_cache.borrow_mut().layout_code(
                        &out.exact_code,
                        &ParseConfig::default(),
                        24.0,
                        ColorRole::Ink,
                    );
                    let ws = out.worksheet_expr.clone();
                    div()
                        .w_full()
                        .p(px(18.0))
                        .rounded(px(theme.radii.card))
                        .bg(to_gpui(c.card))
                        .border_1()
                        .border_color(to_gpui(c.border))
                        .shadow(card_shadow(theme))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(to_gpui(c.muted))
                                        .child(format!(
                                            "{} {} → {}",
                                            val_str.trim(),
                                            self.solvers.unit_from,
                                            self.solvers.unit_to
                                        )),
                                )
                                .child(secondary_btn(
                                    "solver-unit-send",
                                    if is_tr {
                                        "Deftere Gönder"
                                    } else {
                                        "Send to Worksheet"
                                    },
                                    theme,
                                    cx.listener(move |this, _, window, cx| {
                                        this.send_expr_to_worksheet(&ws, window, cx);
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .id("unit-exact-scroll")
                                .w_full()
                                .overflow_x_scroll()
                                .child(div().flex_shrink_0().child(match exact_box {
                                    Some(b) => render_math_box(b, theme),
                                    None => div()
                                        .font_family(MATH_FONT_FAMILY)
                                        .text_size(px(24.0))
                                        .text_color(to_gpui(c.text))
                                        .child(out.exact_code),
                                })),
                        )
                        .child(
                            div()
                                .font_family(MATH_FONT_FAMILY)
                                .text_size(px(15.0))
                                .text_color(to_gpui(c.muted))
                                .child(format!("≈ {}", out.decimal_display)),
                        )
                }
                Err(msg) => error_banner(&msg, theme),
            })
    }

    fn render_solver_calculus(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let mode = self.solvers.calc_mode;

        let (lbl_a, lbl_b, lbl_c) = match mode {
            CalcWizardMode::DefInt => (
                Some(if is_tr {
                    "Alt Sınır (a)"
                } else {
                    "Lower Limit (a)"
                }),
                Some(if is_tr {
                    "Üst Sınır (b)"
                } else {
                    "Upper Limit (b)"
                }),
                None,
            ),
            CalcWizardMode::Limit => (
                Some(if is_tr {
                    "Nokta (a / inf)"
                } else {
                    "Point (a / inf)"
                }),
                Some(if is_tr {
                    "Yön (boş / plus / minus)"
                } else {
                    "Dir (empty / plus / minus)"
                }),
                None,
            ),
            CalcWizardMode::Dsolve => (
                None,
                None,
                Some(if is_tr {
                    "Başlangıç Koşulu (örn. y(0)=1)"
                } else {
                    "Initial Condition (e.g. y(0)=1)"
                }),
            ),
            CalcWizardMode::Rk45 => (
                Some("x₀"),
                Some("y₀"),
                Some(if is_tr { "Bitiş x₁" } else { "Target x₁" }),
            ),
            CalcWizardMode::Diff | CalcWizardMode::IndefInt => (None, None, None),
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(solver_section_header(
                if is_tr {
                    "Kalkülüs & ODE Sihirbazı"
                } else {
                    "Calculus & ODE Wizard"
                },
                if is_tr {
                    "Türev, belirsiz/belirli integral, limit, sembolik ODE (dsolve) ve Dormand–Prince RK45 sayısal çözüm."
                } else {
                    "Guided symbolic differentiation, indefinite/definite integration, limits, symbolic ODEs, and Dormand–Prince RK45."
                },
                theme,
            ))
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    // 6 Mode pills
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(CalcWizardMode::ALL.into_iter().enumerate().map(|(idx, m)| {
                                let sel = m == mode;
                                div()
                                    .id(("calc-wiz-mode", idx))
                                    .cursor_pointer()
                                    .px(px(11.0))
                                    .py(px(5.0))
                                    .rounded_full()
                                    .bg(to_gpui(if sel {
                                        c.chip_primary_bg
                                    } else {
                                        c.bg
                                    }))
                                    .border_1()
                                    .border_color(to_gpui(if sel {
                                        c.chip_primary_bg
                                    } else {
                                        c.border
                                    }))
                                    .text_size(px(12.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(to_gpui(if sel {
                                        c.chip_primary_text
                                    } else {
                                        c.text
                                    }))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.solvers.calc_mode = m;
                                        let (ex, a, b, cc) = match m {
                                            CalcWizardMode::Diff => ("x^3 * sin(x)", "", "", ""),
                                            CalcWizardMode::IndefInt => {
                                                ("x * exp(x^2)", "", "", "")
                                            }
                                            CalcWizardMode::DefInt => {
                                                ("1 / (1 + x^2)", "0", "inf", "")
                                            }
                                            CalcWizardMode::Limit => ("sin(x) / x", "0", "", ""),
                                            CalcWizardMode::Dsolve => (
                                                "y'' + 2*y' + 5*y = 0",
                                                "",
                                                "",
                                                "y(0) = 1, y'(0) = 1",
                                            ),
                                            CalcWizardMode::Rk45 => ("y*(1 - y)", "0", "1/3", "2"),
                                        };
                                        this.solvers
                                            .calc_expr
                                            .update(cx, |i, cx| i.set_text(ex, window, cx));
                                        this.solvers
                                            .calc_param_a
                                            .update(cx, |i, cx| i.set_text(a, window, cx));
                                        this.solvers
                                            .calc_param_b
                                            .update(cx, |i, cx| i.set_text(b, window, cx));
                                        this.solvers
                                            .calc_param_c
                                            .update(cx, |i, cx| i.set_text(cc, window, cx));
                                        cx.notify();
                                    }))
                                    .child(m.label(is_tr))
                            })),
                    )
                    // Expression + Variable
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(10.0))
                            .child(labeled_field(
                                if is_tr {
                                    "İfade / Denklem"
                                } else {
                                    "Expression / Equation"
                                },
                                self.solvers.calc_expr.clone(),
                                true,
                                theme,
                            ))
                            .child(
                                div().w(px(90.0)).flex_shrink_0().child(labeled_field(
                                    if is_tr { "Değişken" } else { "Variable" },
                                    self.solvers.calc_var.clone(),
                                    false,
                                    theme,
                                )),
                            ),
                    )
                    // Conditional extra parameters row
                    .when(lbl_a.is_some() || lbl_b.is_some() || lbl_c.is_some(), |col| {
                        col.child(
                            div()
                                .flex()
                                .gap(px(10.0))
                                .when_some(lbl_a, |row, lbl| {
                                    row.child(labeled_field(
                                        lbl,
                                        self.solvers.calc_param_a.clone(),
                                        true,
                                        theme,
                                    ))
                                })
                                .when_some(lbl_b, |row, lbl| {
                                    row.child(labeled_field(
                                        lbl,
                                        self.solvers.calc_param_b.clone(),
                                        true,
                                        theme,
                                    ))
                                })
                                .when_some(lbl_c, |row, lbl| {
                                    row.child(labeled_field(
                                        lbl,
                                        self.solvers.calc_param_c.clone(),
                                        true,
                                        theme,
                                    ))
                                }),
                        )
                    })
                    .child(
                        div().flex().child(primary_btn(
                            "solver-calc-run",
                            if is_tr { "Hesapla" } else { "Compute" },
                            theme,
                            cx.listener(|this, _, _, cx| this.run_solver_calculus(cx)),
                        )),
                    ),
            )
            .child(self.render_worker_result_card(
                self.solvers.calc_result.as_ref(),
                self.solvers.calc_worksheet_expr.as_deref(),
                "solver-calc-send",
                theme,
                cx,
            ))
    }

    fn render_solver_number_stats(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let stats_raw = self.solvers.stats_data.read(cx).text().to_owned();
        let stats = compute_data_stats(&stats_raw, is_tr);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(solver_section_header(
                if is_tr {
                    "Sayılar Teorisi & İstatistik"
                } else {
                    "Number Theory & Statistics"
                },
                if is_tr {
                    "Tek tamsayı için eşzamanlı asallık/çarpan/totient/bölen analizi, modüler aritmetik ve canlı veri istatistikleri."
                } else {
                    "Simultaneous integer analysis (primality, prime factors, φ(n), divisors), modular arithmetic, and live descriptive statistics."
                },
                theme,
            ))
            // 1. Integer Inspector Card
            .child(
                div()
                    .w_full()
                    .p(px(16.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(10.0))
                            .child(labeled_field(
                                if is_tr {
                                    "Tamsayı n (Asal / Çarpan / φ(n) / Bölenler)"
                                } else {
                                    "Integer n (Primality / Factors / φ(n) / Divisors)"
                                },
                                self.solvers.nt_n.clone(),
                                true,
                                theme,
                            ))
                            .child(primary_btn(
                                "solver-nt-inspect",
                                if is_tr { "İncele" } else { "Inspect" },
                                theme,
                                cx.listener(|this, _, _, cx| this.run_solver_nt_profile(cx)),
                            )),
                    )
                    .when_some(self.solvers.nt_profile.as_ref(), |col, res| match res {
                        Ok(prof) => {
                            let ws = format!("factor({})", prof.n_str);
                            col.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(metric_tile(
                                                if is_tr { "Asal mı?" } else { "Is Prime?" },
                                                prof.is_prime.clone(),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                if is_tr {
                                                    "Asal Çarpanlar"
                                                } else {
                                                    "Prime Factors"
                                                },
                                                prof.factors.clone(),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                "Euler φ(n)",
                                                prof.totient.clone(),
                                                theme,
                                            ))
                                            .child(metric_tile(
                                                if is_tr { "Bölenler" } else { "Divisors" },
                                                prof.divisors.clone(),
                                                theme,
                                            )),
                                    )
                                    .child(div().flex().child(secondary_btn(
                                        "solver-nt-send",
                                        if is_tr {
                                            "Deftere Gönder"
                                        } else {
                                            "Send to Worksheet"
                                        },
                                        theme,
                                        cx.listener(move |this, _, window, cx| {
                                            this.send_expr_to_worksheet(&ws, window, cx);
                                        }),
                                    ))),
                            )
                        }
                        Err(e) => col.child(error_banner(e, theme)),
                    }),
            )
            // 2. Modular Arithmetic Card
            .child(
                div()
                    .w_full()
                    .p(px(16.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(labeled_field("a", self.solvers.nt_mod_a.clone(), true, theme))
                            .child(labeled_field("b", self.solvers.nt_mod_b.clone(), true, theme))
                            .child(labeled_field("m", self.solvers.nt_mod_m.clone(), true, theme)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(primary_btn(
                                "nt-modpow",
                                "a^b mod m",
                                theme,
                                cx.listener(|this, _, _, cx| this.run_solver_nt_mod("modpow", cx)),
                            ))
                            .child(secondary_btn(
                                "nt-modinv",
                                "a⁻¹ mod m",
                                theme,
                                cx.listener(|this, _, _, cx| this.run_solver_nt_mod("modinv", cx)),
                            ))
                            .child(secondary_btn(
                                "nt-gcd",
                                if is_tr { "EBOB(a, b)" } else { "GCD(a, b)" },
                                theme,
                                cx.listener(|this, _, _, cx| this.run_solver_nt_mod("gcd", cx)),
                            ))
                            .child(secondary_btn(
                                "nt-lcm",
                                if is_tr { "EKOK(a, b)" } else { "LCM(a, b)" },
                                theme,
                                cx.listener(|this, _, _, cx| this.run_solver_nt_mod("lcm", cx)),
                            )),
                    )
                    .child(self.render_worker_result_card(
                        self.solvers.nt_mod_result.as_ref(),
                        self.solvers.nt_mod_worksheet_expr.as_deref(),
                        "solver-mod-send",
                        theme,
                        cx,
                    )),
            )
            // 3. Live Data Statistics Card
            .child(
                div()
                    .w_full()
                    .p(px(16.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(labeled_field(
                        if is_tr {
                            "Veri Kümesi (virgülle ayrılmış sayılar)"
                        } else {
                            "Dataset (comma-separated numbers)"
                        },
                        self.solvers.stats_data.clone(),
                        true,
                        theme,
                    ))
                    .child(match stats {
                        Ok(st) => {
                            let ws = st.worksheet_expr.clone();
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(metric_tile("n", st.count.to_string(), theme))
                                        .child(metric_tile(
                                            if is_tr { "Ortalama" } else { "Mean" },
                                            format_clean_f64(st.mean),
                                            theme,
                                        ))
                                        .child(metric_tile(
                                            if is_tr { "Medyan" } else { "Median" },
                                            format_clean_f64(st.median),
                                            theme,
                                        ))
                                        .child(metric_tile(
                                            if is_tr { "Varyans (s²)" } else { "Variance (s²)" },
                                            format_clean_f64(st.variance),
                                            theme,
                                        ))
                                        .child(metric_tile(
                                            if is_tr { "Std Sapma (s)" } else { "Std Dev (s)" },
                                            format_clean_f64(st.stddev),
                                            theme,
                                        ))
                                        .child(metric_tile(
                                            "Min / Max",
                                            format!(
                                                "{} / {}",
                                                format_clean_f64(st.min),
                                                format_clean_f64(st.max)
                                            ),
                                            theme,
                                        )),
                                )
                                .child(div().flex().child(secondary_btn(
                                    "solver-stats-send",
                                    if is_tr {
                                        "Deftere Gönder"
                                    } else {
                                        "Send to Worksheet"
                                    },
                                    theme,
                                    cx.listener(move |this, _, window, cx| {
                                        this.send_expr_to_worksheet(&ws, window, cx);
                                    }),
                                )))
                        }
                        Err(e) => error_banner(&e, theme),
                    }),
            )
    }

    fn render_worker_result_card(
        &self,
        res: Option<&Result<ResultDto, String>>,
        ws_expr: Option<&str>,
        send_id: &'static str,
        theme: &Theme,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;

        if self.solvers.busy {
            return div()
                .w_full()
                .p(px(14.0))
                .rounded(px(theme.radii.card))
                .bg(to_gpui(c.step_bg))
                .text_size(px(12.5))
                .text_color(to_gpui(c.muted))
                .child(if is_tr {
                    "Hesaplanıyor…"
                } else {
                    "Computing…"
                });
        }

        let Some(res) = res else {
            return div();
        };

        match res {
            Ok(dto) => {
                let exact_box = if !dto.exact_code.is_empty() && dto.exact_code.len() <= 240 {
                    self.math_cache.borrow_mut().layout_code(
                        &dto.exact_code,
                        &ParseConfig::default(),
                        23.0,
                        ColorRole::Ink,
                    )
                } else {
                    None
                };
                let shown = if dto.exact_unicode.is_empty() {
                    dto.exact_code.clone()
                } else {
                    dto.exact_unicode.clone()
                };
                let ws_owned = ws_expr.map(str::to_owned);
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(to_gpui(c.muted))
                                    .child(if is_tr {
                                        "= Tam Sonuç"
                                    } else {
                                        "= Exact Result"
                                    }),
                            )
                            .when_some(ws_owned, |row, expr| {
                                row.child(secondary_btn(
                                    send_id,
                                    if is_tr {
                                        "Deftere Gönder"
                                    } else {
                                        "Send to Worksheet"
                                    },
                                    theme,
                                    cx.listener(move |this, _, window, cx| {
                                        this.send_expr_to_worksheet(&expr, window, cx);
                                    }),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{send_id}-scroll")))
                            .w_full()
                            .overflow_x_scroll()
                            .child(
                                div().flex_shrink_0().child(match exact_box {
                                    Some(b) => render_math_box(b, theme),
                                    None => div()
                                        .font_family(CODE_FONT_FAMILY)
                                        .text_size(px(15.0))
                                        .text_color(to_gpui(c.text))
                                        .child(shown),
                                }),
                            ),
                    )
                    .when_some(dto.decimal_guaranteed.clone(), |col, dec| {
                        col.child(
                            div()
                                .font_family(MATH_FONT_FAMILY)
                                .text_size(px(14.5))
                                .text_color(to_gpui(c.muted))
                                .child(if dec.contains('≈') {
                                    dec
                                } else {
                                    format!("≈ {dec}")
                                }),
                        )
                    })
                    .when(!dto.steps.is_empty(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .p(px(12.0))
                                .rounded(px(10.0))
                                .bg(to_gpui(c.step_bg))
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .children(dto.steps.iter().enumerate().map(|(i, st)| {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .font_family(CODE_FONT_FAMILY)
                                                .text_size(px(12.0))
                                                .text_color(to_gpui(c.text))
                                                .child(format!(
                                                    "{}. {}  →  {}",
                                                    i + 1,
                                                    st.before,
                                                    st.after
                                                )),
                                        )
                                        .child(
                                            div()
                                                .pl(px(14.0))
                                                .text_size(px(11.0))
                                                .text_color(to_gpui(c.muted))
                                                .child(st.why.clone()),
                                        )
                                })),
                        )
                    })
            }
            Err(err) => error_banner(err, theme),
        }
    }
}

// ============================================================================
// UI Building Blocks (Shared Clean Helpers)
// ============================================================================

fn render_triangle_diagram(sol: Option<TriangleSolution>, theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    let stroke_color = to_gpui(c.primary);
    let fill_color = to_gpui(c.primary.with_alpha(0.08));

    let lbl_a = sol.map_or_else(
        || "a".to_owned(),
        |s| format!("a = {}", format_clean_f64(s.a)),
    );
    let lbl_b = sol.map_or_else(
        || "b".to_owned(),
        |s| format!("b = {}", format_clean_f64(s.b)),
    );
    let lbl_c = sol.map_or_else(
        || "c".to_owned(),
        |s| format!("c = {}", format_clean_f64(s.c)),
    );

    div()
        .w(px(240.0))
        .h(px(188.0))
        .flex_shrink_0()
        .rounded(px(12.0))
        .bg(to_gpui(c.step_bg))
        .border_1()
        .border_color(to_gpui(c.border))
        .relative()
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds: Bounds<Pixels>, _, window, _| {
                    let x0 = f32::from(bounds.origin.x);
                    let y0 = f32::from(bounds.origin.y);
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    // Clean schematic triangle vertices: C (top), A (bottom-left), B (bottom-right)
                    let p_a = point(px(x0 + w * 0.17), px(y0 + h * 0.78));
                    let p_b = point(px(x0 + w * 0.83), px(y0 + h * 0.78));
                    let p_c = point(px(x0 + w * 0.44), px(y0 + h * 0.22));

                    let mut fill_pb = PathBuilder::fill();
                    fill_pb.move_to(p_a);
                    fill_pb.line_to(p_b);
                    fill_pb.line_to(p_c);
                    fill_pb.close();
                    if let Ok(path) = fill_pb.build() {
                        window.paint_path(path, fill_color);
                    }

                    let mut stroke_pb = PathBuilder::stroke(px(2.2));
                    stroke_pb.move_to(p_a);
                    stroke_pb.line_to(p_b);
                    stroke_pb.line_to(p_c);
                    stroke_pb.line_to(p_a);
                    if let Ok(path) = stroke_pb.build() {
                        window.paint_path(path, stroke_color);
                    }
                },
            )
            .size_full(),
        )
        // Vertex labels: C (top), A (bottom-left), B (bottom-right)
        .child(
            div()
                .absolute()
                .left(px(98.0))
                .top(px(14.0))
                .font_family(MATH_FONT_FAMILY)
                .text_size(px(15.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.primary))
                .child("C"),
        )
        .child(
            div()
                .absolute()
                .left(px(22.0))
                .top(px(142.0))
                .font_family(MATH_FONT_FAMILY)
                .text_size(px(15.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.primary))
                .child("A"),
        )
        .child(
            div()
                .absolute()
                .right(px(22.0))
                .top(px(142.0))
                .font_family(MATH_FONT_FAMILY)
                .text_size(px(15.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.primary))
                .child("B"),
        )
        // Opposite side labels: b (A-C left), a (B-C right), c (A-B bottom)
        .child(
            div()
                .absolute()
                .left(px(14.0))
                .top(px(78.0))
                .font_family(MATH_FONT_FAMILY)
                .text_size(px(12.5))
                .text_color(to_gpui(c.text))
                .child(lbl_b),
        )
        .child(
            div()
                .absolute()
                .right(px(12.0))
                .top(px(78.0))
                .font_family(MATH_FONT_FAMILY)
                .text_size(px(12.5))
                .text_color(to_gpui(c.text))
                .child(lbl_a),
        )
        .child(
            div()
                .absolute()
                .left(px(90.0))
                .bottom(px(14.0))
                .font_family(MATH_FONT_FAMILY)
                .text_size(px(12.5))
                .text_color(to_gpui(c.text))
                .child(lbl_c),
        )
}

fn unit_pill_column(
    heading: &'static str,
    id_prefix: &'static str,
    units: &[(&'static str, &'static str)],
    selected: &str,
    is_from: bool,
    theme: &Theme,
    cx: &mut Context<'_, MathrixWorkspace>,
) -> gpui::Div {
    let c = theme.colors;
    div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.muted))
                .child(heading),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(5.0))
                .children(units.iter().enumerate().map(|(idx, &(sym, disp))| {
                    let active = sym == selected;
                    div()
                        .id((id_prefix, idx))
                        .cursor_pointer()
                        .px(px(9.0))
                        .py(px(4.0))
                        .rounded(px(7.0))
                        .bg(to_gpui(if active { theme.math.exact_badge } else { c.bg }))
                        .border_1()
                        .border_color(to_gpui(if active {
                            c.primary.with_alpha(0.45)
                        } else {
                            c.border
                        }))
                        .font_family(CODE_FONT_FAMILY)
                        .text_size(px(11.5))
                        .font_weight(if active {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::MEDIUM
                        })
                        .text_color(to_gpui(if active { theme.math.exact } else { c.text }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_from {
                                sym.clone_into(&mut this.solvers.unit_from);
                            } else {
                                sym.clone_into(&mut this.solvers.unit_to);
                            }
                            cx.notify();
                        }))
                        .child(disp)
                })),
        )
}

fn solver_section_header(title: &'static str, subtitle: &'static str, theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(20.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.text))
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(to_gpui(c.muted))
                .child(subtitle),
        )
}

fn labeled_field(
    label: &'static str,
    input: Entity<ExprInput>,
    flex_grow: bool,
    theme: &Theme,
) -> gpui::Div {
    let c = theme.colors;
    let d = div()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.muted))
                .child(label),
        )
        .child(input);
    if flex_grow { d.flex_1() } else { d }
}

fn metric_tile(label: &'static str, value: String, theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    div()
        .min_w(px(120.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(9.0))
        .bg(to_gpui(c.step_bg))
        .border_1()
        .border_color(to_gpui(c.border))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(to_gpui(c.muted))
                .child(label),
        )
        .child(
            div()
                .font_family(CODE_FONT_FAMILY)
                .text_size(px(13.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.text))
                .child(value),
        )
}

fn primary_btn(
    id: &'static str,
    label: &'static str,
    theme: &Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors;
    div()
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .px(px(14.0))
        .py(px(8.0))
        .rounded(px(9.0))
        .bg(to_gpui(c.chip_primary_bg))
        .text_size(px(12.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(to_gpui(c.chip_primary_text))
        .on_click(on_click)
        .child(label)
}

fn secondary_btn(
    id: &'static str,
    label: &'static str,
    theme: &Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors;
    div()
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .px(px(11.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(to_gpui(c.bg))
        .border_1()
        .border_color(to_gpui(c.border))
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(to_gpui(c.text))
        .on_click(on_click)
        .child(label)
}

fn error_banner(msg: &str, theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    div()
        .w_full()
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(to_gpui(c.step_bg))
        .border_1()
        .border_color(to_gpui(theme.math.error.with_alpha(0.45)))
        .text_size(px(12.5))
        .text_color(to_gpui(theme.math.error))
        .child(msg.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_6_field_solver_handles_all_cases_and_ambiguous_ssa() {
        // SSS 3-4-5 right triangle
        let (k, s, _) =
            solve_triangle_from_6_fields(Some(3.0), Some(4.0), Some(5.0), None, None, None, false)
                .unwrap();
        assert_eq!(k, TriangleKind::Sss);
        assert_eq!(s.len(), 1);
        assert!((s[0].area - 6.0).abs() < 1e-9);
        assert!(classify_triangle_type(&s[0], false).contains("Right"));

        // Permuted SAS (b=4, c=5, A=36.8698976°) -> a≈3
        let (k, s, _) = solve_triangle_from_6_fields(
            None,
            Some(4.0),
            Some(5.0),
            Some(36.869_897_645_8),
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(k, TriangleKind::Sas);
        assert!((s[0].a - 3.0).abs() < 1e-6);

        // Permuted ASA (B=60°, C=60°, a=10) -> equilateral
        let (k, s, _) = solve_triangle_from_6_fields(
            Some(10.0),
            None,
            None,
            None,
            Some(60.0),
            Some(60.0),
            false,
        )
        .unwrap();
        assert_eq!(k, TriangleKind::Asa);
        assert!((s[0].b - 10.0).abs() < 1e-9);
        assert!(classify_triangle_type(&s[0], true).contains("Eşkenar"));

        // SSA ambiguous 2-solution case: a=7, b=10, A=30°
        let (k, s, _) = solve_triangle_from_6_fields(
            Some(7.0),
            Some(10.0),
            None,
            Some(30.0),
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(k, TriangleKind::Ssa);
        assert_eq!(s.len(), 2);

        // AAA rejected cleanly
        assert!(
            solve_triangle_from_6_fields(
                None,
                None,
                None,
                Some(60.0),
                Some(60.0),
                Some(60.0),
                true
            )
            .is_err()
        );
    }

    #[test]
    fn unit_converter_covers_all_10_categories_and_exact_pi_angles() {
        for cat in UnitCategory::ALL {
            let (from, to) = cat.default_pair();
            let out = convert_units_live("100", from, to)
                .unwrap_or_else(|e| panic!("failed {cat:?} ({from}->{to}): {e}"));
            assert!(!out.exact_code.is_empty());
            assert!(out.worksheet_expr.starts_with("convert(100,"));
        }
        let deg_rad = convert_units_live("180", "deg", "rad").unwrap();
        assert_eq!(deg_rad.exact_code, "pi");
    }

    #[test]
    fn matrix_expression_builder_and_stats_work_cleanly() {
        let mut cells = vec!["0".to_owned(); 16];
        cells[0] = "1".to_owned();
        cells[1] = "2".to_owned();
        cells[4] = "3".to_owned();
        cells[5] = "4".to_owned();
        assert_eq!(
            build_matrix_expression(2, &cells, MatrixOp::Det),
            "det([[1, 2], [3, 4]])"
        );
        let st = compute_data_stats("10, 20, 30, 40", false).unwrap();
        assert_eq!(st.count, 4);
        assert!((st.mean - 25.0).abs() < 1e-12);
        assert!((st.median - 25.0).abs() < 1e-12);
    }
}
