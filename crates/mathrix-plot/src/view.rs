//! Interactive 120 FPS GPUI [`PlotView`] supporting `SceneKind::Curve2D` and `SceneKind::Polar2D`
//! (`MIT OR Apache-2.0`).

use std::f64::consts::TAU;
use std::sync::{Arc, Mutex};

use gpui::{
    Bounds, ContentMask, Context, EventEmitter, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, Point, ScrollDelta, ScrollEvent, SharedString, Window,
    canvas, div, fill, hsla, point, prelude::*, px, size,
};
use mathrix_eval_vm::{PlotPolylines, Program, sample_curve_2d, sample_polar_2d};
use mathrix_ir::{
    AngleMode, Arena, EvalContext, ExprId, Func, Node, RelOp, SymbolId, SymbolTable, lower,
};
use mathrix_proto::{PlotConfigDto, SceneKind};
use mathrix_syntax::{ParseConfig, parse};
use mathrix_theme::{HslaColor, Theme, ThemeMode};

use crate::rich_scenes::{
    OrbitCamera, RichSceneData, compile_rich_scene_with_options, paint_rich_scene,
};
use crate::viewport::{
    MAX_SPAN, POLAR_SPOKE_DEGREES, PlotViewport, clip_segment_rect, format_tick_label, nice_ticks,
    polar_radii,
};

/// Default sampling resolution per frame (keeps 120 FPS interactive pan/zoom crisp and sub-ms).
const CURVE_SAMPLES: usize = 720;
const POLAR_SAMPLES: usize = 960;

/// Events emitted by [`PlotView`] to its host drawer container.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PlotViewEvent {
    /// User clicked the plot drawer's close (`✕`) button.
    CloseRequested,
}

/// Localized UI labels injected by the host application (defaults to crisp English).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlotLabels {
    pub title_2d: String,
    pub title_polar: String,
    pub reset_label: String,
    pub empty_label: String,
    pub hint_pan_zoom: String,
    pub unsupported_scene: String,
}

impl Default for PlotLabels {
    fn default() -> Self {
        Self {
            title_2d: "2D Plot".to_owned(),
            title_polar: "Polar Plot".to_owned(),
            reset_label: "Reset".to_owned(),
            empty_label: "Select a function or polar curve to plot".to_owned(),
            hint_pan_zoom: "drag to pan · scroll to zoom".to_owned(),
            unsupported_scene: "Plot scene kind is not yet supported in 2D plotter".to_owned(),
        }
    }
}

/// Highlighted root marker `(label, x_value)` rendered on `Curve2D` plots (e.g. `x₁ = 2 − √2`).
#[derive(Clone, Debug, PartialEq)]
pub struct RootMarker {
    pub label: String,
    pub x: f64,
}

/// Specification for a single curve in a multi-curve [`PlotView`] (GeoGebra-style `Graphing` studio).
#[derive(Clone, Debug, PartialEq)]
pub struct PlotSeriesSpec {
    pub id: u64,
    pub expr: String,
    pub kind: SceneKind,
    pub visible: bool,
    pub color_index: usize,
    pub exact_roots: Vec<RootMarker>,
}

/// Headless compiled & sampled result for one series entry in [`sample_series_headless`].
#[derive(Clone, Debug)]
pub struct SampledSeriesEntry {
    pub id: u64,
    pub expr: String,
    pub kind: SceneKind,
    pub visible: bool,
    pub color_index: usize,
    pub polylines: PlotPolylines,
    pub error: Option<String>,
}

/// Compiles and samples multiple Cartesian and/or `Polar2D` curves onto a shared [`PlotViewport`].
///
/// Errors in one curve are isolated to that entry (`error: Some(...)`) so valid curves still draw.
pub fn sample_series_headless(
    specs: &[PlotSeriesSpec],
    viewport: &PlotViewport,
) -> Vec<SampledSeriesEntry> {
    specs
        .iter()
        .map(|spec| {
            if !spec.visible {
                return SampledSeriesEntry {
                    id: spec.id,
                    expr: spec.expr.clone(),
                    kind: spec.kind,
                    visible: false,
                    color_index: spec.color_index,
                    polylines: PlotPolylines::default(),
                    error: None,
                };
            }
            match compile_plot_program(&spec.expr, spec.kind) {
                Ok((prog, _)) => {
                    let polylines = match spec.kind {
                        SceneKind::Polar2D => sample_polar_2d(
                            &prog,
                            viewport.theta_min,
                            viewport.theta_max,
                            POLAR_SAMPLES,
                        ),
                        _ => sample_curve_2d(
                            &prog,
                            viewport.x_min,
                            viewport.x_max,
                            viewport.y_min,
                            viewport.y_max,
                            CURVE_SAMPLES,
                        ),
                    };
                    SampledSeriesEntry {
                        id: spec.id,
                        expr: spec.expr.clone(),
                        kind: spec.kind,
                        visible: true,
                        color_index: spec.color_index,
                        polylines,
                        error: None,
                    }
                }
                Err(err) => SampledSeriesEntry {
                    id: spec.id,
                    expr: spec.expr.clone(),
                    kind: spec.kind,
                    visible: true,
                    color_index: spec.color_index,
                    polylines: PlotPolylines::default(),
                    error: Some(err),
                },
            }
        })
        .collect()
}

struct CompiledSeries {
    kind: SceneKind,
    visible: bool,
    color_index: usize,
    program: Option<Program>,
    polylines: Arc<PlotPolylines>,
    exact_roots: Vec<RootMarker>,
}

/// Headless compiled & sampled plot scene (testable without opening a GPU window).
#[derive(Clone, Debug)]
pub struct SampledScene {
    pub kind: SceneKind,
    pub expr_display: String,
    pub var_name: String,
    pub viewport: PlotViewport,
    pub polylines: PlotPolylines,
    pub exact_roots: Vec<RootMarker>,
}

/// Compiles and samples a [`PlotConfigDto`] headlessly using `mathrix-eval-vm`.
///
/// Explicitly rejects unsupported [`SceneKind`] variants (such as `Surface3D`) rather than
/// silently sampling them as `Curve2D`.
pub fn sample_plot_config(
    cfg: &PlotConfigDto,
    exact_roots: Vec<RootMarker>,
) -> Result<(Program, SampledScene), String> {
    if !matches!(cfg.kind, SceneKind::Curve2D | SceneKind::Polar2D) {
        return Err(format!(
            "unsupported plot scene kind `{:?}` (only 2D Cartesian and Polar2D are supported)",
            cfg.kind
        ));
    }
    let mut vp = PlotViewport::from_config(cfg);
    let (prog, var_name) = compile_plot_program(&cfg.expr, cfg.kind)?;
    let polylines = match cfg.kind {
        SceneKind::Polar2D => {
            let poly = sample_polar_2d(&prog, vp.theta_min, vp.theta_max, POLAR_SAMPLES);
            // Auto-fit default bounds around the sampled polar bounding box.
            if (vp.x_min - (-10.0)).abs() < 1e-6 && (vp.x_max - 10.0).abs() < 1e-6 {
                vp.fit_polar_bounds(
                    poly.x_bounds[0],
                    poly.x_bounds[1],
                    poly.y_bounds[0],
                    poly.y_bounds[1],
                );
            }
            poly
        }
        SceneKind::Curve2D => {
            // Auto-fit viewport to include exact solved roots when opening with default bounds.
            if !exact_roots.is_empty()
                && (vp.x_min - (-10.0)).abs() < 1e-6
                && (vp.x_max - 10.0).abs() < 1e-6
            {
                let xs: Vec<f64> = exact_roots.iter().map(|r| r.x).collect();
                vp.fit_roots(&xs);
            }
            sample_curve_2d(&prog, vp.x_min, vp.x_max, vp.y_min, vp.y_max, CURVE_SAMPLES)
        }
        _ => unreachable!("checked above"),
    };
    let scene = SampledScene {
        kind: cfg.kind,
        expr_display: cfg.expr.clone(),
        var_name,
        viewport: vp,
        polylines,
        exact_roots,
    };
    Ok((prog, scene))
}

/// Compiles a user/canonical expression string into a 1-variable `mathrix-eval-vm::Program`.
///
/// Automatically extracts:
/// - `y = f(x)`, `f(x) = rhs`, `lhs = rhs` -> `lhs - rhs` for `Curve2D`
/// - `r = f(theta)`, `ρ = f(theta)`, `r(theta) = f(theta)`, `ρ(theta) = f(theta)` for `Polar2D`
pub fn compile_plot_program(expr_str: &str, kind: SceneKind) -> Result<(Program, String), String> {
    if !matches!(kind, SceneKind::Curve2D | SceneKind::Polar2D) {
        return Err(format!("unsupported plot scene kind `{kind:?}`"));
    }
    let parsed = parse(expr_str, &ParseConfig::default());
    if parsed.ast.has_errors() {
        let msg = parsed
            .diagnostics
            .first()
            .map_or_else(|| "syntax error".to_owned(), |d| d.message.clone());
        return Err(msg);
    }

    let mut arena = Arena::default();
    let mut syms = SymbolTable::new();
    // Plotting evaluates trig functions in radians (for polar `θ ∈ [0, 2π]` and standard
    // real-analysis Cartesian graphs).
    let ctx = EvalContext {
        angle: AngleMode::Radian,
        ..EvalContext::default()
    };
    let lowered = lower(&parsed.ast, &mut arena, &mut syms, &ctx).map_err(|e| e.to_string())?;

    let target = match arena.get(lowered).clone() {
        Node::Rel(RelOp::Eq, lhs, rhs) => match (kind, arena.get(lhs)) {
            (SceneKind::Polar2D, Node::Symbol(s)) if is_polar_radius_name(syms.name(*s)) => rhs,
            (SceneKind::Polar2D, Node::Apply(Func::User(f), args))
                if args.len() == 1 && is_polar_radius_name(syms.name(*f)) =>
            {
                rhs
            }
            (SceneKind::Curve2D, Node::Symbol(s)) if syms.name(*s).eq_ignore_ascii_case("y") => rhs,
            (SceneKind::Curve2D, Node::Apply(Func::User(f), args))
                if args.len() == 1 && is_cartesian_fn_name(syms.name(*f)) =>
            {
                rhs
            }
            _ => arena.sub(lhs, rhs).map_err(|e| e.to_string())?,
        },
        _ => lowered,
    };

    let free_syms = collect_free_syms(&arena, target);
    let (var_sym, var_name) = choose_plot_var(&mut syms, &free_syms, kind)?;
    let prog = Program::compile(&arena, &syms, target, &[var_sym]).map_err(|e| e.to_string())?;
    Ok((prog, var_name))
}

fn is_polar_radius_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("r") || name == "ρ"
}

fn is_cartesian_fn_name(name: &str) -> bool {
    matches!(name, "y" | "Y" | "f" | "g" | "h")
}

fn collect_free_syms(arena: &Arena, root: ExprId) -> Vec<SymbolId> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        match arena.get(id) {
            Node::Symbol(s) => {
                if !out.contains(s) {
                    out.push(*s);
                }
            }
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Constant(_)
            | Node::Matrix { .. }
            | Node::Str(_) => {}
        }
    }
    out
}

fn choose_plot_var(
    syms: &mut SymbolTable,
    free: &[SymbolId],
    kind: SceneKind,
) -> Result<(SymbolId, String), String> {
    if free.is_empty() {
        let default_name = match kind {
            SceneKind::Polar2D => "theta",
            _ => "x",
        };
        let id = syms.intern(default_name);
        return Ok((id, default_name.to_owned()));
    }
    if free.len() == 1 {
        let s = free[0];
        return Ok((s, syms.name(s).to_owned()));
    }
    let preferred: &[&str] = match kind {
        SceneKind::Polar2D => &["theta", "θ", "t", "phi", "φ"],
        _ => &["x", "t", "u"],
    };
    for &p in preferred {
        if free.iter().any(|&sym| syms.name(sym) == p) {
            return Err(format!(
                "expression contains multiple free variables (including `{p}`); 2D plot requires 1 variable"
            ));
        }
    }
    Err("2D plot requires at most 1 free variable".to_owned())
}

/// Interactive 120 FPS GPUI 2D Cartesian & `Polar2D` plot view.
pub struct PlotView {
    theme: Theme,
    angle_mode: AngleMode,
    program: Option<Program>,
    viewport: PlotViewport,
    default_viewport: PlotViewport,
    expr_label: String,
    var_name: String,
    polylines: Arc<PlotPolylines>,
    rich_scene: Option<Arc<RichSceneData>>,
    orbit: OrbitCamera,
    extra_series: Vec<CompiledSeries>,
    multi_mode: bool,
    show_header: bool,
    exact_roots: Vec<RootMarker>,
    error_message: Option<String>,
    hover_world: Option<(f64, f64)>,
    drag_last: Option<Point<Pixels>>,
    canvas_bounds: Arc<Mutex<Bounds<Pixels>>>,
    last_domain_aspect: f32,
    labels: PlotLabels,
}

impl EventEmitter<PlotViewEvent> for PlotView {}

impl std::fmt::Debug for PlotView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlotView")
            .field("kind", &self.viewport.kind)
            .field("expr_label", &self.expr_label)
            .field("branches", &self.polylines.polylines.len())
            .finish_non_exhaustive()
    }
}

impl PlotView {
    /// Creates an empty plot view styled with `theme`.
    pub fn new(theme: Theme) -> Self {
        Self {
            theme,
            angle_mode: AngleMode::Degree,
            program: None,
            viewport: PlotViewport::default(),
            default_viewport: PlotViewport::default(),
            expr_label: String::new(),
            var_name: "x".to_owned(),
            polylines: Arc::new(PlotPolylines::default()),
            rich_scene: None,
            orbit: OrbitCamera::default(),
            extra_series: Vec::new(),
            multi_mode: false,
            show_header: true,
            exact_roots: Vec::new(),
            error_message: None,
            hover_world: None,
            drag_last: None,
            canvas_bounds: Arc::new(Mutex::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(420.0), px(460.0)),
            ))),
            last_domain_aspect: 0.0,
            labels: PlotLabels::default(),
        }
    }

    /// Updates localized UI strings from the host application.
    pub fn set_labels(&mut self, labels: PlotLabels, cx: &mut Context<'_, Self>) {
        self.labels = labels;
        cx.notify();
    }

    /// Toggles whether the built-in 44 px header strip is shown (disable when embedding compact
    /// plots inside worksheet cards or full-canvas `Graphing` studio views).
    pub fn set_show_header(&mut self, show: bool, cx: &mut Context<'_, Self>) {
        if self.show_header != show {
            self.show_header = show;
            cx.notify();
        }
    }

    /// Replaces the displayed curve set with an arbitrary list of Cartesian & `Polar2D` curves
    /// painted simultaneously on one shared interactive GPU coordinate plane.
    pub fn set_series(&mut self, specs: &[PlotSeriesSpec], cx: &mut Context<'_, Self>) {
        self.multi_mode = true;
        self.program = None;
        self.rich_scene = None;
        self.polylines = Arc::new(PlotPolylines::default());
        self.exact_roots.clear();
        self.error_message = None;
        self.extra_series.clear();

        let all_polar = !specs.is_empty()
            && specs
                .iter()
                .filter(|s| s.visible)
                .all(|s| s.kind == SceneKind::Polar2D)
            && specs.iter().any(|s| s.visible);
        self.viewport.kind = if all_polar {
            SceneKind::Polar2D
        } else {
            SceneKind::Curve2D
        };

        let mut compiled = Vec::with_capacity(specs.len());
        let mut first_err: Option<String> = None;
        for spec in specs {
            if !spec.visible {
                compiled.push(CompiledSeries {
                    kind: spec.kind,
                    visible: false,
                    color_index: spec.color_index,
                    program: None,
                    polylines: Arc::new(PlotPolylines::default()),
                    exact_roots: spec.exact_roots.clone(),
                });
                continue;
            }
            match compile_plot_program(&spec.expr, spec.kind) {
                Ok((prog, _)) => {
                    let sampled = match spec.kind {
                        SceneKind::Polar2D => sample_polar_2d(
                            &prog,
                            self.viewport.theta_min,
                            self.viewport.theta_max,
                            POLAR_SAMPLES,
                        ),
                        _ => sample_curve_2d(
                            &prog,
                            self.viewport.x_min,
                            self.viewport.x_max,
                            self.viewport.y_min,
                            self.viewport.y_max,
                            CURVE_SAMPLES,
                        ),
                    };
                    compiled.push(CompiledSeries {
                        kind: spec.kind,
                        visible: true,
                        color_index: spec.color_index,
                        program: Some(prog),
                        polylines: Arc::new(sampled),
                        exact_roots: spec.exact_roots.clone(),
                    });
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                    compiled.push(CompiledSeries {
                        kind: spec.kind,
                        visible: true,
                        color_index: spec.color_index,
                        program: None,
                        polylines: Arc::new(PlotPolylines::default()),
                        exact_roots: Vec::new(),
                    });
                }
            }
        }
        let any_valid = compiled.iter().any(|s| s.visible && s.program.is_some());
        if !any_valid {
            self.error_message = first_err;
        }
        self.extra_series = compiled;
        cx.notify();
    }

    /// Updates the displayed angle unit (`Deg` / `Rad`) for `Polar2D` footer & hover readouts.
    pub fn set_angle_mode(&mut self, mode: AngleMode, cx: &mut Context<'_, Self>) {
        if self.angle_mode != mode {
            self.angle_mode = mode;
            cx.notify();
        }
    }

    /// Updates the active theme palette cleanly without discarding the current plot.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<'_, Self>) {
        self.theme = theme;
        cx.notify();
    }

    /// Returns the active serializable [`PlotConfigDto`] if a curve is currently plotted.
    pub fn current_config(&self) -> Option<PlotConfigDto> {
        if self.expr_label.is_empty() {
            return None;
        }
        Some(self.viewport.to_config(self.expr_label.clone()))
    }

    /// Returns the current plot compilation error message, if the last scene failed to parse.
    #[must_use]
    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    /// Returns the currently displayed rich `(SceneKind, expr)` when a rich 3D/Field/Complex scene
    /// is active.
    #[must_use]
    pub fn active_rich_scene(&self) -> Option<(SceneKind, &str)> {
        self.rich_scene
            .as_ref()
            .map(|_| (self.viewport.kind, self.expr_label.as_str()))
    }

    /// Compiles and displays a 2D Cartesian curve `y = f(x)` with optional exact root markers.
    pub fn set_curve_2d(
        &mut self,
        expr: &str,
        exact_roots: Vec<RootMarker>,
        cx: &mut Context<'_, Self>,
    ) {
        let cfg = PlotConfigDto {
            kind: SceneKind::Curve2D,
            expr: expr.to_owned(),
            ..PlotConfigDto::default()
        };
        self.apply_config_with_roots(&cfg, exact_roots, cx);
    }

    /// Compiles and displays a `Polar2D` curve `r = f(θ)`.
    pub fn set_polar_2d(&mut self, expr: &str, cx: &mut Context<'_, Self>) {
        let cfg = PlotConfigDto {
            kind: SceneKind::Polar2D,
            expr: expr.to_owned(),
            ..PlotConfigDto::default()
        };
        self.apply_config_with_roots(&cfg, Vec::new(), cx);
    }

    /// Applies any serialized [`PlotConfigDto`] (used by Live IPC `render_plot_scene` and `.mathrix`
    /// persistence).
    pub fn apply_config(&mut self, cfg: &PlotConfigDto, cx: &mut Context<'_, Self>) {
        self.apply_config_with_roots(cfg, Vec::new(), cx);
    }

    /// Displays a rich 3D, Vector Field, Phase Portrait, Complex Domain Coloring, LP Polytope,
    /// or Modular Elliptic Curve scene directly inside [`PlotView`].
    pub fn set_rich_scene(&mut self, kind: SceneKind, expr: &str, cx: &mut Context<'_, Self>) {
        let cfg = PlotConfigDto {
            kind,
            expr: expr.to_owned(),
            ..PlotConfigDto::default()
        };
        self.apply_config_with_roots(&cfg, Vec::new(), cx);
    }

    /// Applies `cfg` together with optional exact solver [`RootMarker`] highlights.
    pub fn apply_config_with_roots(
        &mut self,
        cfg: &PlotConfigDto,
        exact_roots: Vec<RootMarker>,
        cx: &mut Context<'_, Self>,
    ) {
        self.multi_mode = false;
        self.extra_series.clear();
        self.expr_label.clone_from(&cfg.expr);
        self.hover_world = None;
        self.drag_last = None;
        if matches!(
            cfg.kind,
            SceneKind::Surface3D
                | SceneKind::Frenet3D
                | SceneKind::VectorField
                | SceneKind::PhasePortrait
                | SceneKind::DomainColoring
                | SceneKind::LpPolytope
                | SceneKind::ModularEC
        ) {
            self.program = None;
            self.polylines = Arc::new(PlotPolylines::default());
            self.exact_roots.clear();
            let mut vp = PlotViewport::from_config(cfg);
            let aspect = self.canvas_aspect();
            if cfg.kind == SceneKind::DomainColoring {
                if (vp.x_min - (-10.0)).abs() < 1e-6 && (vp.x_max - 10.0).abs() < 1e-6 {
                    vp.x_min = -3.5;
                    vp.x_max = 3.5;
                    vp.y_min = -3.5;
                    vp.y_max = 3.5;
                }
                fit_equal_aspect_viewport(&mut vp, aspect);
                self.last_domain_aspect = aspect;
            } else {
                self.last_domain_aspect = 0.0;
            }
            self.orbit = OrbitCamera::default();
            match compile_rich_scene_with_options(cfg.kind, &cfg.expr, &vp, aspect, false) {
                Ok(scene) => {
                    // Auto-fit initial viewport for LP Polytope & Modular EC so pan/zoom and ticks
                    // align cleanly with the actual feasible polygon / finite-field lattice.
                    match &scene {
                        RichSceneData::LpPolytope { polygon, .. } => {
                            let mut max_x = 6.0_f64;
                            let mut max_y = 6.0_f64;
                            for &(px_v, py_v) in polygon {
                                max_x = max_x.max(px_v * 1.25);
                                max_y = max_y.max(py_v * 1.25);
                            }
                            vp.x_min = -max_x * 0.14;
                            vp.x_max = max_x;
                            vp.y_min = -max_y * 0.14;
                            vp.y_max = max_y;
                        }
                        RichSceneData::ModularEC { p, .. } => {
                            let pf = (*p as f64).max(5.0);
                            let pad = (pf * 0.08).max(0.8);
                            vp.x_min = -pad;
                            vp.x_max = pf + pad;
                            vp.y_min = -pad;
                            vp.y_max = pf + pad;
                            fit_equal_aspect_viewport(&mut vp, aspect);
                        }
                        _ => {}
                    }
                    self.viewport = vp.clone();
                    self.default_viewport = vp;
                    self.rich_scene = Some(Arc::new(scene));
                    self.error_message = None;
                }
                Err(err) => {
                    self.viewport = vp.clone();
                    self.default_viewport = vp;
                    self.rich_scene = None;
                    self.error_message = Some(err);
                }
            }
            cx.notify();
            return;
        }
        self.rich_scene = None;
        if !matches!(cfg.kind, SceneKind::Curve2D | SceneKind::Polar2D) {
            self.program = None;
            self.polylines = Arc::new(PlotPolylines::default());
            self.exact_roots.clear();
            self.error_message = Some(self.labels.unsupported_scene.clone());
            cx.notify();
            return;
        }
        match sample_plot_config(cfg, exact_roots) {
            Ok((prog, sampled)) => {
                self.program = Some(prog);
                self.var_name = sampled.var_name;
                self.viewport = sampled.viewport.clone();
                self.default_viewport = sampled.viewport;
                self.polylines = Arc::new(sampled.polylines);
                self.exact_roots = sampled.exact_roots;
                self.error_message = None;
            }
            Err(err) => {
                self.program = None;
                self.polylines = Arc::new(PlotPolylines::default());
                self.exact_roots.clear();
                self.error_message = Some(err);
            }
        }
        cx.notify();
    }

    /// Resets pan/zoom back to the scene's initial fitted viewport.
    pub fn reset_view(&mut self, cx: &mut Context<'_, Self>) {
        self.viewport = self.default_viewport.clone();
        self.orbit = OrbitCamera::default();
        if let Some(rs) = &self.rich_scene {
            let kind = rs.kind();
            let aspect = self.canvas_aspect();
            if kind == SceneKind::DomainColoring {
                fit_equal_aspect_viewport(&mut self.viewport, aspect);
                self.last_domain_aspect = aspect;
            }
            if !rs.is_3d()
                && let Ok(rebuilt) = compile_rich_scene_with_options(
                    kind,
                    &self.expr_label,
                    &self.viewport,
                    aspect,
                    false,
                )
            {
                self.rich_scene = Some(Arc::new(rebuilt));
            }
            cx.notify();
            return;
        }
        if self.multi_mode || self.viewport.kind != SceneKind::Polar2D {
            self.resample();
        }
        cx.notify();
    }

    fn resample(&mut self) {
        if self.multi_mode {
            for s in &mut self.extra_series {
                if !s.visible || s.kind == SceneKind::Polar2D {
                    continue;
                }
                if let Some(prog) = &s.program {
                    s.polylines = Arc::new(sample_curve_2d(
                        prog,
                        self.viewport.x_min,
                        self.viewport.x_max,
                        self.viewport.y_min,
                        self.viewport.y_max,
                        CURVE_SAMPLES,
                    ));
                }
            }
            return;
        }
        let Some(prog) = &self.program else {
            return;
        };
        let sampled = match self.viewport.kind {
            SceneKind::Polar2D => sample_polar_2d(
                prog,
                self.viewport.theta_min,
                self.viewport.theta_max,
                POLAR_SAMPLES,
            ),
            SceneKind::Curve2D => sample_curve_2d(
                prog,
                self.viewport.x_min,
                self.viewport.x_max,
                self.viewport.y_min,
                self.viewport.y_max,
                CURVE_SAMPLES,
            ),
            _ => return,
        };
        self.polylines = Arc::new(sampled);
    }

    fn canvas_rect(&self) -> Bounds<Pixels> {
        self.canvas_bounds
            .lock()
            .map_or_else(|e| *e.into_inner(), |g| *g)
    }

    fn canvas_aspect(&self) -> f32 {
        let rect = self.canvas_rect();
        let w = f32::from(rect.size.width).max(1.0);
        let h = f32::from(rect.size.height).max(1.0);
        (w / h).clamp(0.4, 2.5)
    }

    fn has_active_plot(&self) -> bool {
        if self.rich_scene.is_some() {
            return true;
        }
        if self.multi_mode {
            self.extra_series
                .iter()
                .any(|s| s.visible && s.program.is_some())
        } else {
            self.program.is_some()
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, _w: &mut Window, cx: &mut Context<'_, Self>) {
        if ev.button == MouseButton::Left && (self.has_active_plot() || self.multi_mode) {
            self.drag_last = Some(ev.position);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, _ev: &MouseUpEvent, _w: &mut Window, cx: &mut Context<'_, Self>) {
        if self.drag_last.take().is_some() {
            // Rebuild full-resolution DomainColoring / PhasePortrait once drag finishes so active
            // dragging stays silky-smooth at 120 FPS with crisp final detail on release.
            if let Some(rs) = &self.rich_scene {
                let kind = rs.kind();
                if matches!(kind, SceneKind::DomainColoring | SceneKind::PhasePortrait) {
                    let aspect = self.canvas_aspect();
                    if kind == SceneKind::DomainColoring {
                        self.last_domain_aspect = aspect;
                    }
                    if let Ok(rebuilt) = compile_rich_scene_with_options(
                        kind,
                        &self.expr_label,
                        &self.viewport,
                        aspect,
                        false,
                    ) {
                        self.rich_scene = Some(Arc::new(rebuilt));
                    }
                }
            }
            cx.notify();
        }
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<'_, Self>) {
        let rect = self.canvas_rect();
        let w = f32::from(rect.size.width).max(1.0);
        let h = f32::from(rect.size.height).max(1.0);
        let mut changed = false;

        if let Some(prev) = self.drag_last {
            if ev.pressed_button == Some(MouseButton::Left) {
                let dx = f32::from(ev.position.x - prev.x);
                let dy = f32::from(ev.position.y - prev.y);
                self.drag_last = Some(ev.position);
                if self.rich_scene.as_ref().is_some_and(|r| r.is_3d()) {
                    self.orbit.yaw += f64::from(dx) * 0.012;
                    self.orbit.pitch =
                        (self.orbit.pitch + f64::from(dy) * 0.012).clamp(-1.45, 1.45);
                } else {
                    self.viewport.pan_pixels(dx, dy, w, h);
                    if let Some(rs) = &self.rich_scene {
                        let kind = rs.kind();
                        // DomainColoring slides its cached world-anchored bitmap at 120 FPS and
                        // rebuilds on mouse-up; PhasePortrait previews arrows only during drag.
                        if matches!(kind, SceneKind::VectorField | SceneKind::PhasePortrait)
                            && let Ok(rebuilt) = compile_rich_scene_with_options(
                                kind,
                                &self.expr_label,
                                &self.viewport,
                                (w / h).clamp(0.4, 2.5),
                                true,
                            )
                        {
                            self.rich_scene = Some(Arc::new(rebuilt));
                        }
                    } else if self.multi_mode || self.viewport.kind != SceneKind::Polar2D {
                        self.resample();
                    }
                }
                changed = true;
            } else {
                self.drag_last = None;
                changed = true;
            }
        }

        let local_x = f32::from(ev.position.x - rect.origin.x);
        let local_y = f32::from(ev.position.y - rect.origin.y);
        let new_hover = if local_x >= 0.0 && local_x <= w && local_y >= 0.0 && local_y <= h {
            Some(self.viewport.local_to_world(local_x, local_y, w, h))
        } else {
            None
        };
        if new_hover != self.hover_world {
            self.hover_world = new_hover;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn on_scroll_wheel(&mut self, ev: &ScrollEvent, _w: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.has_active_plot() && !self.multi_mode {
            return;
        }
        let rect = self.canvas_rect();
        let w = f32::from(rect.size.width).max(1.0);
        let h = f32::from(rect.size.height).max(1.0);
        let local_x = f32::from(ev.position.x - rect.origin.x);
        let local_y = f32::from(ev.position.y - rect.origin.y);

        let delta_y: f64 = match ev.delta {
            ScrollDelta::Lines(pt) => f64::from(pt.y),
            ScrollDelta::Pixels(pt) => f64::from(f32::from(pt.y)) / 36.0,
        };
        let factor = 0.88_f64.powf(delta_y.clamp(-6.0, 6.0));
        if self.rich_scene.as_ref().is_some_and(|r| r.is_3d()) {
            self.orbit.zoom = (self.orbit.zoom / factor).clamp(0.35, 3.5);
            cx.notify();
            return;
        }
        self.viewport.zoom_at_local(factor, local_x, local_y, w, h);
        if let Some(rs) = &self.rich_scene {
            let kind = rs.kind();
            let aspect = (w / h).clamp(0.4, 2.5);
            if kind == SceneKind::DomainColoring {
                self.last_domain_aspect = aspect;
            }
            if matches!(
                kind,
                SceneKind::VectorField | SceneKind::PhasePortrait | SceneKind::DomainColoring
            ) && let Ok(rebuilt) = compile_rich_scene_with_options(
                kind,
                &self.expr_label,
                &self.viewport,
                aspect,
                false,
            ) {
                self.rich_scene = Some(Arc::new(rebuilt));
            }
            cx.notify();
            return;
        }
        // Polar2D samples depend only on [theta_min, theta_max]; panning/zooming needs zero VM work!
        if self.multi_mode || self.viewport.kind != SceneKind::Polar2D {
            self.resample();
        }
        cx.notify();
    }

    fn combined_root_markers(&self) -> Vec<RootMarker> {
        if self.multi_mode {
            let mut out = Vec::new();
            for s in &self.extra_series {
                if s.visible {
                    out.extend(s.exact_roots.iter().cloned());
                }
            }
            return out;
        }
        if !self.exact_roots.is_empty() {
            return self.exact_roots.clone();
        }
        let var = if self.var_name.is_empty() {
            "x"
        } else {
            &self.var_name
        };
        self.polylines
            .roots
            .iter()
            .take(6)
            .enumerate()
            .map(|(i, &[x, _])| RootMarker {
                label: format!("{var}{} ≈ {:.3}", subscript_digit(i + 1), x),
                x,
            })
            .collect()
    }
}

impl Render for PlotView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let is_dark = self.theme.mode == ThemeMode::Dark;
        let curve_color = to_gpui(self.theme.plot[0]);
        let root_color = to_gpui(self.theme.plot[1]);
        // Ultra-light Desmos/Apple grid lines for maximum visual clarity.
        let grid_color = to_gpui(c.text.with_alpha(if is_dark { 0.10 } else { 0.08 }));
        let axis_color = to_gpui(c.muted.with_alpha(if is_dark { 0.72 } else { 0.65 }));
        let crosshair_color = to_gpui(c.primary.with_alpha(0.30));
        let bg_color = to_gpui(c.card);
        let label_bg = to_gpui(c.card.with_alpha(0.88));

        let kind_badge = match self.viewport.kind {
            SceneKind::Polar2D => self.labels.title_polar.clone(),
            SceneKind::Surface3D => "3D Surface".to_owned(),
            SceneKind::Frenet3D => "3D Frenet".to_owned(),
            SceneKind::VectorField => "Vector Field".to_owned(),
            SceneKind::PhasePortrait => "Phase Portrait".to_owned(),
            SceneKind::DomainColoring => "Domain Coloring".to_owned(),
            SceneKind::LpPolytope => "LP Polytope".to_owned(),
            SceneKind::ModularEC => "Modular EC".to_owned(),
            _ => self.labels.title_2d.clone(),
        };
        // Auto-snap DomainColoring aspect ratio whenever the real layout canvas aspect diverges
        // from the bitmap's compiled aspect (> 6%) so unit circles stay geometrically circular!
        let rect = self.canvas_rect();
        let canvas_w = f32::from(rect.size.width).max(160.0);
        let canvas_h = f32::from(rect.size.height).max(160.0);
        let live_aspect = (canvas_w / canvas_h).clamp(0.4, 2.5);
        if self.drag_last.is_none()
            && self.viewport.kind == SceneKind::DomainColoring
            && self.rich_scene.is_some()
            && (live_aspect - self.last_domain_aspect).abs() > 0.06
        {
            fit_equal_aspect_viewport(&mut self.viewport, live_aspect);
            self.last_domain_aspect = live_aspect;
            if let Ok(rebuilt) = compile_rich_scene_with_options(
                SceneKind::DomainColoring,
                &self.expr_label,
                &self.viewport,
                live_aspect,
                false,
            ) {
                self.rich_scene = Some(Arc::new(rebuilt));
            }
        }

        let reset_label = self.labels.reset_label.clone();
        let hover_text = match self.viewport.kind {
            SceneKind::Surface3D | SceneKind::Frenet3D => {
                let yaw_deg = self.orbit.yaw.to_degrees().rem_euclid(360.0);
                let pitch_deg = self.orbit.pitch.to_degrees();
                format!(
                    "yaw {yaw_deg:.0}° · pitch {pitch_deg:.0}° · zoom {:.2}×  ·  drag to orbit · scroll to zoom",
                    self.orbit.zoom
                )
            }
            SceneKind::DomainColoring => self.hover_world.map_or_else(
                || {
                    format!(
                        "Re ∈ [{}, {}]  ·  Im ∈ [{}, {}]  ·  {}",
                        format_tick_label(self.viewport.x_min),
                        format_tick_label(self.viewport.x_max),
                        format_tick_label(self.viewport.y_min),
                        format_tick_label(self.viewport.y_max),
                        self.labels.hint_pan_zoom
                    )
                },
                |(wx, wy)| {
                    let sign = if wy < 0.0 { "−" } else { "+" };
                    format!(
                        "z = {:.3} {sign} {:.3}i   |z| = {:.3}",
                        wx,
                        wy.abs(),
                        wx.hypot(wy)
                    )
                },
            ),
            SceneKind::ModularEC => {
                if let Some(RichSceneData::ModularEC { p, a, b, order, .. }) =
                    self.rich_scene.as_deref()
                {
                    if let Some((wx, wy)) = self.hover_world {
                        format!(
                            "E(𝔽_{p}): y² ≡ x³ + {a}x + {b}  ·  #E = {order}  ·  ({wx:.1}, {wy:.1})"
                        )
                    } else {
                        format!(
                            "E(𝔽_{p}): y² ≡ x³ + {a}x + {b} (mod {p})  ·  #E = {order}  ·  {}",
                            self.labels.hint_pan_zoom
                        )
                    }
                } else {
                    self.labels.hint_pan_zoom.clone()
                }
            }
            _ => self.hover_world.map_or_else(
                || match self.viewport.kind {
                    SceneKind::Polar2D => match self.angle_mode {
                        AngleMode::Degree => {
                            format!("θ ∈ [0°, 360°] · {}", self.labels.hint_pan_zoom)
                        }
                        AngleMode::Radian => {
                            format!("θ ∈ [0, 2π] · {}", self.labels.hint_pan_zoom)
                        }
                    },
                    _ => format!(
                        "x ∈ [{}, {}]  ·  y ∈ [{}, {}]  ·  {}",
                        format_tick_label(self.viewport.x_min),
                        format_tick_label(self.viewport.x_max),
                        format_tick_label(self.viewport.y_min),
                        format_tick_label(self.viewport.y_max),
                        self.labels.hint_pan_zoom
                    ),
                },
                |(wx, wy)| {
                    self.viewport
                        .format_hover_with_angle(wx, wy, self.angle_mode)
                },
            ),
        };

        let roots = self.combined_root_markers();
        let root_chips = if self.show_header {
            roots.clone()
        } else {
            Vec::new()
        };
        let viewport_snap = self.viewport.clone();
        let curves_snap: Vec<(Arc<PlotPolylines>, Hsla)> = if self.multi_mode {
            self.extra_series
                .iter()
                .filter(|s| s.visible && s.program.is_some())
                .map(|s| {
                    let col = to_gpui(self.theme.plot[s.color_index % self.theme.plot.len()]);
                    (Arc::clone(&s.polylines), col)
                })
                .collect()
        } else if self.program.is_some() {
            vec![(Arc::clone(&self.polylines), curve_color)]
        } else {
            Vec::new()
        };
        let hover_snap = self.hover_world;
        let rich_snap = self.rich_scene.clone();
        let orbit_snap = self.orbit;
        let theme_snap = self.theme.clone();
        let bounds_sink = Arc::clone(&self.canvas_bounds);
        let has_plot = rich_snap.is_some() || !curves_snap.is_empty() || self.multi_mode;
        let show_header = self.show_header;

        // Adaptive tick density sized to the live canvas dimensions so ticks never crowd.
        let x_target = ((canvas_w / 78.0).floor() as usize).clamp(3, 8);
        let y_target = ((canvas_h / 54.0).floor() as usize).clamp(3, 8);
        let x_ticks = Arc::new(nice_ticks(
            self.viewport.x_min,
            self.viewport.x_max,
            x_target,
        ));
        let y_ticks = Arc::new(nice_ticks(
            self.viewport.y_min,
            self.viewport.y_max,
            y_target,
        ));
        let x_ticks_paint = Arc::clone(&x_ticks);
        let y_ticks_paint = Arc::clone(&y_ticks);

        // Build clean, non-overlapping Cartesian tick labels for ALL 2D coordinate scenes
        // (Curve2D, VectorField, PhasePortrait, DomainColoring, LpPolytope, ModularEC).
        let show_cartesian_ticks = has_plot
            && matches!(
                self.viewport.kind,
                SceneKind::Curve2D
                    | SceneKind::VectorField
                    | SceneKind::PhasePortrait
                    | SceneKind::DomainColoring
                    | SceneKind::LpPolytope
                    | SceneKind::ModularEC
            );
        let (x_positioned, y_positioned) = if show_cartesian_ticks {
            let mut xs: Vec<(f32, String)> = Vec::new();
            let mut last_x_px = f32::NEG_INFINITY;
            let mut has_origin_x = false;
            let is_complex = self.viewport.kind == SceneKind::DomainColoring;
            for &tx in x_ticks.iter() {
                let (lx, _) = self.viewport.world_to_local(tx, 0.0, canvas_w, canvas_h);
                if lx.is_finite() && lx >= 44.0 && lx <= canvas_w - 28.0 && (lx - last_x_px) >= 64.0
                {
                    if tx.abs() < 1e-12 {
                        has_origin_x = true;
                    }
                    xs.push((lx, format_tick_label(tx)));
                    last_x_px = lx;
                }
            }
            let mut ys: Vec<(f32, String)> = Vec::new();
            let mut last_y_px = f32::NEG_INFINITY;
            for &ty in y_ticks.iter().rev() {
                if has_origin_x && ty.abs() < 1e-12 {
                    continue; // Avoid duplicate "0" label collision near the origin.
                }
                let (_, ly) = self.viewport.world_to_local(0.0, ty, canvas_w, canvas_h);
                if ly.is_finite() && ly >= 14.0 && ly <= canvas_h - 32.0 && (ly - last_y_px) >= 40.0
                {
                    let lbl = if is_complex && ty.abs() > 1e-12 {
                        format!("{}i", format_tick_label(ty))
                    } else {
                        format_tick_label(ty)
                    };
                    ys.push((ly, lbl));
                    last_y_px = ly;
                }
            }
            (xs, ys)
        } else {
            (Vec::new(), Vec::new())
        };

        // Projected 3D X / Y / Z axis tip labels & scene legend for Surface3D / Frenet3D.
        let mut labels_3d: Vec<(f32, f32, String, Hsla)> = Vec::new();
        let mut legend_badge: Option<String> = None;
        if let Some(rs) = &rich_snap {
            match rs.as_ref() {
                RichSceneData::Surface3D { z_min, z_max, .. } => {
                    let scale3 = f64::from(canvas_w.min(canvas_h)) * 0.145;
                    let cx3 = canvas_w * 0.5;
                    let cy3 = canvas_h * 0.5;
                    for (end, lbl, col) in [
                        ([3.25, 0.0, 0.0], "X", hsla(0.02, 0.72, 0.56, 0.95)),
                        ([0.0, 3.25, 0.0], "Y", hsla(0.45, 0.68, 0.44, 0.95)),
                        ([0.0, 0.0, 2.45], "Z", hsla(0.64, 0.70, 0.56, 0.95)),
                    ] {
                        let (sx, sy, _) = orbit_snap.project(end, cx3, cy3, scale3);
                        if sx.is_finite()
                            && sy.is_finite()
                            && sx >= 8.0
                            && sx <= canvas_w - 24.0
                            && sy >= 8.0
                            && sy <= canvas_h - 24.0
                        {
                            labels_3d.push((sx - 8.0, sy - 8.0, lbl.to_owned(), col));
                        }
                    }
                    legend_badge = Some(format!(
                        "z ∈ [{}, {}]",
                        format_tick_label(*z_min),
                        format_tick_label(*z_max)
                    ));
                }
                RichSceneData::Frenet3D { .. } => {
                    let scale3 = f64::from(canvas_w.min(canvas_h)) * 0.34;
                    let cx3 = canvas_w * 0.5;
                    let cy3 = canvas_h * 0.5;
                    for (end, lbl, col) in [
                        ([1.32, 0.0, 0.0], "X", hsla(0.02, 0.72, 0.56, 0.95)),
                        ([0.0, 1.32, 0.0], "Y", hsla(0.45, 0.68, 0.44, 0.95)),
                        ([0.0, 0.0, 1.32], "Z", hsla(0.64, 0.70, 0.56, 0.95)),
                    ] {
                        let (sx, sy, _) = orbit_snap.project(end, cx3, cy3, scale3);
                        if sx.is_finite()
                            && sy.is_finite()
                            && sx >= 8.0
                            && sx <= canvas_w - 24.0
                            && sy >= 8.0
                            && sy <= canvas_h - 24.0
                        {
                            labels_3d.push((sx - 8.0, sy - 8.0, lbl.to_owned(), col));
                        }
                    }
                    legend_badge = Some("T (coral) · N (teal) · B (violet)".to_owned());
                }
                RichSceneData::DomainColoring { .. } => {
                    legend_badge =
                        Some("arg(f) = hue · |f| = contours · zero = ● · pole = ○".to_owned());
                }
                RichSceneData::LpPolytope {
                    optimum: Some((ox_v, oy_v)),
                    ..
                } => {
                    legend_badge = Some(format!(
                        "opt ({}, {})",
                        format_tick_label(*ox_v),
                        format_tick_label(*oy_v)
                    ));
                }
                _ => {}
            }
        }

        // Cardinal polar angle labels (`0° / 90° / 180° / 270°` or `0 / π/2 / π / 3π/2`) + ring ticks.
        let polar_labels: Vec<(f32, f32, String)> =
            if has_plot && self.viewport.kind == SceneKind::Polar2D {
                let mut out = Vec::new();
                let max_r = self
                    .viewport
                    .x_min
                    .abs()
                    .max(self.viewport.x_max.abs())
                    .max(self.viewport.y_min.abs())
                    .max(self.viewport.y_max.abs())
                    .min(MAX_SPAN);
                let rings = polar_radii(max_r, 4);
                let mut last_rx = f32::NEG_INFINITY;
                for r in &rings {
                    let (lx, ly) = self.viewport.world_to_local(*r, 0.0, canvas_w, canvas_h);
                    if lx.is_finite()
                        && ly.is_finite()
                        && lx >= 24.0
                        && lx <= canvas_w - 36.0
                        && ly >= 16.0
                        && ly <= canvas_h - 24.0
                        && (lx - last_rx) >= 48.0
                    {
                        out.push((
                            lx - 10.0,
                            (ly + 4.0).min(canvas_h - 18.0),
                            format_tick_label(*r),
                        ));
                        last_rx = lx;
                    }
                }
                let cardinals: [(&str, &str, f32, f32); 4] = [
                    ("0°", "0", canvas_w - 30.0, (canvas_h * 0.5 - 8.0).max(8.0)),
                    ("90°", "π/2", (canvas_w * 0.5 - 14.0).max(8.0), 8.0),
                    ("180°", "π", 8.0, (canvas_h * 0.5 - 8.0).max(8.0)),
                    (
                        "270°",
                        "3π/2",
                        (canvas_w * 0.5 - 16.0).max(8.0),
                        (canvas_h - 20.0).max(8.0),
                    ),
                ];
                for (deg_lbl, rad_lbl, x, y) in cardinals {
                    let lbl = match self.angle_mode {
                        AngleMode::Degree => deg_lbl,
                        AngleMode::Radian => rad_lbl,
                    };
                    out.push((x, y, lbl.to_owned()));
                }
                out
            } else {
                Vec::new()
            };

        div()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(to_gpui(c.card))
            // Optional Clean Header Strip (44px) — omitted when embedded inside worksheet card / Graphing studio
            .when(show_header, |root| {
                root.child(
                    div()
                        .h(px(44.0))
                        .flex_shrink_0()
                        .px(px(12.0))
                        .border_b_1()
                        .border_color(to_gpui(c.border))
                        .bg(to_gpui(c.sidebar))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(to_gpui(c.bg))
                                        .border_1()
                                        .border_color(to_gpui(c.border))
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(to_gpui(c.text))
                                        .child(kind_badge),
                                )
                                .when(!self.expr_label.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(to_gpui(c.text))
                                            .child(self.expr_label.clone()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("plot-reset-btn")
                                        .cursor_pointer()
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(7.0))
                                        .bg(to_gpui(c.card))
                                        .border_1()
                                        .border_color(to_gpui(c.border))
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(to_gpui(c.muted))
                                        .on_click(cx.listener(|this, _, _, cx| this.reset_view(cx)))
                                        .child(reset_label),
                                )
                                .child(
                                    div()
                                        .id("plot-close-btn")
                                        .cursor_pointer()
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .rounded(px(7.0))
                                        .bg(to_gpui(c.card))
                                        .border_1()
                                        .border_color(to_gpui(c.border))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(12.0))
                                        .text_color(to_gpui(c.muted))
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            cx.emit(PlotViewEvent::CloseRequested);
                                        }))
                                        .child("×"),
                                ),
                        ),
                )
            })
            // Interactive GPU Canvas Area (strictly clipped via `overflow_hidden` + `ContentMask` + Liang-Barsky!)
            .child(
                div()
                    .id("plot-canvas-container")
                    .flex_1()
                    .w_full()
                    .min_h(px(0.0))
                    .relative()
                    .overflow_hidden()
                    .bg(bg_color)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_scroll(cx.listener(Self::on_scroll_wheel))
                    .when(has_plot, |container| {
                        container.child(
                            canvas(
                                move |bounds, _window, _cx| {
                                    if let Ok(mut g) = bounds_sink.lock() {
                                        *g = bounds;
                                    }
                                    bounds
                                },
                                move |bounds, _, window, _cx| {
                                    // Clip EVERY painted GPU path/quad strictly to the canvas rect!
                                    window.with_content_mask(
                                        Some(ContentMask { bounds }),
                                        |window| {
                                            if let Some(rs) = &rich_snap {
                                                window.paint_quad(fill(bounds, bg_color));
                                                paint_rich_scene(
                                                    rs,
                                                    orbit_snap,
                                                    &viewport_snap,
                                                    bounds,
                                                    &theme_snap,
                                                    window,
                                                );
                                            } else {
                                                paint_plot_scene(
                                                    window,
                                                    bounds,
                                                    &viewport_snap,
                                                    &curves_snap,
                                                    &x_ticks_paint,
                                                    &y_ticks_paint,
                                                    &roots,
                                                    hover_snap,
                                                    grid_color,
                                                    axis_color,
                                                    root_color,
                                                    crosshair_color,
                                                    bg_color,
                                                );
                                            }
                                        },
                                    );
                                },
                            )
                            .size_full(),
                        )
                    })
                    // Non-overlapping Cartesian tick labels positioned directly at their gridlines
                    .when(!x_positioned.is_empty() || !y_positioned.is_empty(), |container| {
                        container
                            .children(x_positioned.into_iter().map(|(lx, lbl)| {
                                div()
                                    .absolute()
                                    .bottom(px(6.0))
                                    .left(px((lx - 24.0).clamp(40.0, (canvas_w - 52.0).max(40.0))))
                                    .w(px(48.0))
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .px(px(4.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(label_bg)
                                            .text_size(px(10.0))
                                            .text_color(to_gpui(c.muted))
                                            .child(lbl),
                                    )
                            }))
                            .children(y_positioned.into_iter().map(|(ly, lbl)| {
                                div()
                                    .absolute()
                                    .left(px(6.0))
                                    .top(px((ly - 8.0).clamp(6.0, (canvas_h - 32.0).max(6.0))))
                                    .px(px(4.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(label_bg)
                                    .text_size(px(10.0))
                                    .text_color(to_gpui(c.muted))
                                    .child(lbl)
                            }))
                    })
                    // Clean Polar2D cardinal spoke & ring labels
                    .when(!polar_labels.is_empty(), |container| {
                        container.children(polar_labels.into_iter().map(|(x, y, lbl)| {
                            div()
                                .absolute()
                                .left(px(x.max(4.0)))
                                .top(px(y.max(4.0)))
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(label_bg)
                                .text_size(px(10.0))
                                .text_color(to_gpui(c.muted))
                                .child(lbl)
                        }))
                    })
                    // Projected 3D X / Y / Z axis tip labels
                    .when(!labels_3d.is_empty(), |container| {
                        container.children(labels_3d.into_iter().map(|(x, y, lbl, col)| {
                            div()
                                .absolute()
                                .left(px(x.max(4.0)))
                                .top(px(y.max(4.0)))
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(label_bg)
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(col)
                                .child(lbl)
                        }))
                    })
                    // Compact floating rich-scene legend badge (top-right)
                    .when_some(legend_badge, |container, text| {
                        container.child(
                            div()
                                .absolute()
                                .top(px(10.0))
                                .right(px(10.0))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .bg(label_bg)
                                .border_1()
                                .border_color(to_gpui(c.border.with_alpha(0.75)))
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(to_gpui(c.muted))
                                .child(text),
                        )
                    })
                    .when(!has_plot, |container| {
                        let msg = self
                            .error_message
                            .clone()
                            .unwrap_or_else(|| self.labels.empty_label.clone());
                        let fg = if self.error_message.is_some() {
                            to_gpui(self.theme.math.error)
                        } else {
                            to_gpui(c.muted)
                        };
                        container.child(
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .p(px(24.0))
                                .text_size(px(13.0))
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            )
            // Optional detected/exact roots badge row (clean non-overlapping wrap)
            .when(!root_chips.is_empty(), |col| {
                col.child(
                    div()
                        .flex_shrink_0()
                        .px(px(12.0))
                        .py(px(8.0))
                        .border_t_1()
                        .border_color(to_gpui(c.border))
                        .bg(to_gpui(c.sidebar))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .children(root_chips.into_iter().enumerate().map(|(i, rm)| {
                            div()
                                .id((SharedString::from("plot-root-chip"), i))
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded_full()
                                .bg(to_gpui(c.card))
                                .border_1()
                                .border_color(root_color)
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(to_gpui(c.text))
                                .child(rm.label)
                        })),
                )
            })
            // Footer: Single-line clipped live hover coordinates
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(30.0))
                    .px(px(12.0))
                    .border_t_1()
                    .border_color(to_gpui(c.border))
                    .bg(to_gpui(c.sidebar))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .text_color(to_gpui(c.muted))
                    .child(hover_text),
            )
    }
}

/// Adjusts `vp.y_min` / `vp.y_max` around their midpoint so 1 world unit along X equals 1 world
/// unit along Y on a canvas with aspect ratio `width / height` (keeps circles circular!).
fn fit_equal_aspect_viewport(vp: &mut PlotViewport, aspect: f32) {
    let a = f64::from(aspect.clamp(0.4, 2.5));
    let x_span = (vp.x_max - vp.x_min).abs().max(1e-6);
    let y_mid = f64::midpoint(vp.y_min, vp.y_max);
    let half_y = 0.5 * (x_span / a);
    vp.y_min = y_mid - half_y;
    vp.y_max = y_mid + half_y;
}

#[allow(clippy::too_many_arguments)]
fn paint_plot_scene(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    vp: &PlotViewport,
    curves: &[(Arc<PlotPolylines>, Hsla)],
    x_ticks: &[f64],
    y_ticks: &[f64],
    roots: &[RootMarker],
    hover_world: Option<(f64, f64)>,
    grid_color: Hsla,
    axis_color: Hsla,
    root_color: Hsla,
    crosshair_color: Hsla,
    bg_color: Hsla,
) {
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);
    let min_x = ox;
    let min_y = oy;
    let max_x = ox + w;
    let max_y = oy + h;

    // Raw projection to screen coordinates (may be outside bounds; clipped below!).
    let project_raw = |wx: f64, wy: f64| -> Option<(f32, f32)> {
        if !(wx.is_finite() && wy.is_finite()) {
            return None;
        }
        let (lx, ly) = vp.world_to_local(wx, wy, w, h);
        let sx = ox + lx;
        let sy = oy + ly;
        if sx.is_finite() && sy.is_finite() && sx.abs() < 1e7 && sy.abs() < 1e7 {
            Some((sx, sy))
        } else {
            None
        }
    };

    let paint_clipped_line =
        |window: &mut Window, p0: (f32, f32), p1: (f32, f32), stroke_w: f32, color: Hsla| {
            if let Some((cx0, cy0, cx1, cy1)) =
                clip_segment_rect(p0.0, p0.1, p1.0, p1.1, min_x, min_y, max_x, max_y)
            {
                let mut line = PathBuilder::stroke(px(stroke_w));
                line.move_to(point(px(cx0), px(cy0)));
                line.line_to(point(px(cx1), px(cy1)));
                if let Ok(path) = line.build() {
                    window.paint_path(path, color);
                }
            }
        };

    // 1. Background grid (Polar concentric circles + spokes OR Cartesian grid lines).
    if vp.kind == SceneKind::Polar2D {
        let max_r = vp
            .x_min
            .abs()
            .max(vp.x_max.abs())
            .max(vp.y_min.abs())
            .max(vp.y_max.abs())
            .min(MAX_SPAN);
        let spoke_r = (max_r * 1.45).min(MAX_SPAN);

        // Concentric radial circles `r = step, 2*step, ...`.
        for r in polar_radii(max_r, 4) {
            let steps = 96usize;
            let mut prev_raw: Option<(f32, f32)> = None;
            let mut ring = PathBuilder::stroke(px(1.0));
            let mut started = false;
            for i in 0..=steps {
                let ang = TAU * (i as f64) / (steps as f64);
                let cur = project_raw(r * ang.cos(), r * ang.sin());
                if let (Some(p0), Some(p1)) = (prev_raw, cur) {
                    if let Some((cx0, cy0, cx1, cy1)) =
                        clip_segment_rect(p0.0, p0.1, p1.0, p1.1, min_x, min_y, max_x, max_y)
                    {
                        if !started {
                            ring.move_to(point(px(cx0), px(cy0)));
                            started = true;
                        }
                        ring.line_to(point(px(cx1), px(cy1)));
                        if (cx1 - p1.0).abs() > 0.5 || (cy1 - p1.1).abs() > 0.5 {
                            if let Ok(path) = ring.build() {
                                window.paint_path(path, grid_color);
                            }
                            ring = PathBuilder::stroke(px(1.0));
                            started = false;
                        }
                    } else if started {
                        if let Ok(path) = ring.build() {
                            window.paint_path(path, grid_color);
                        }
                        ring = PathBuilder::stroke(px(1.0));
                        started = false;
                    }
                }
                prev_raw = cur;
            }
            if started && let Ok(path) = ring.build() {
                window.paint_path(path, grid_color);
            }
        }

        // Angular spoke rays (every 30° + 45° diagonals).
        if let Some(center) = project_raw(0.0, 0.0) {
            for &deg in POLAR_SPOKE_DEGREES {
                let rad = deg.to_radians();
                if let Some(tip) = project_raw(spoke_r * rad.cos(), spoke_r * rad.sin()) {
                    paint_clipped_line(window, center, tip, 1.0, grid_color);
                }
            }
        }
    } else {
        for &tx in x_ticks {
            if let (Some(p0), Some(p1)) = (project_raw(tx, vp.y_min), project_raw(tx, vp.y_max)) {
                paint_clipped_line(window, p0, p1, 1.0, grid_color);
            }
        }
        for &ty in y_ticks {
            if let (Some(p0), Some(p1)) = (project_raw(vp.x_min, ty), project_raw(vp.x_max, ty)) {
                paint_clipped_line(window, p0, p1, 1.0, grid_color);
            }
        }
    }

    // 2. Principal X and Y axes through the origin (0, 0).
    if vp.y_min <= 0.0
        && vp.y_max >= 0.0
        && let (Some(p0), Some(p1)) = (project_raw(vp.x_min, 0.0), project_raw(vp.x_max, 0.0))
    {
        paint_clipped_line(window, p0, p1, 1.25, axis_color);
    }
    if vp.x_min <= 0.0
        && vp.x_max >= 0.0
        && let (Some(p0), Some(p1)) = (project_raw(0.0, vp.y_min), project_raw(0.0, vp.y_max))
    {
        paint_clipped_line(window, p0, p1, 1.25, axis_color);
    }

    // 3. Hover crosshair hairlines (strictly inside canvas).
    if let Some((hx, hy)) = hover_world
        && let Some((sx, sy)) = project_raw(hx, hy)
        && sx >= min_x
        && sx <= max_x
        && sy >= min_y
        && sy <= max_y
    {
        paint_clipped_line(window, (sx, min_y), (sx, max_y), 1.0, crosshair_color);
        paint_clipped_line(window, (min_x, sy), (max_x, sy), 1.0, crosshair_color);
    }

    // 4. Asymptote-safe disconnected polylines — Liang-Barsky clipped for EVERY visible series!
    for (polylines, curve_color) in curves {
        let curve_color = *curve_color;
        for seg in &polylines.polylines {
            if seg.len() < 2 {
                continue;
            }
            let mut builder = PathBuilder::stroke(px(2.2));
            let mut started = false;
            let mut last_pt: Option<(f32, f32)> = None;
            let mut prev_raw: Option<(f32, f32)> = None;

            for &[wx, wy] in seg {
                let cur = project_raw(wx, wy);
                if let (Some(p0), Some(p1)) = (prev_raw, cur) {
                    if let Some((cx0, cy0, cx1, cy1)) =
                        clip_segment_rect(p0.0, p0.1, p1.0, p1.1, min_x, min_y, max_x, max_y)
                    {
                        let continuous = last_pt.is_some_and(|(lx, ly)| {
                            (lx - cx0).abs() <= 0.75 && (ly - cy0).abs() <= 0.75
                        });
                        if !started || !continuous {
                            if started && let Ok(path) = builder.build() {
                                window.paint_path(path, curve_color);
                            }
                            builder = PathBuilder::stroke(px(2.2));
                            builder.move_to(point(px(cx0), px(cy0)));
                            started = true;
                        }
                        builder.line_to(point(px(cx1), px(cy1)));
                        last_pt = Some((cx1, cy1));
                    } else if started {
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, curve_color);
                        }
                        builder = PathBuilder::stroke(px(2.2));
                        started = false;
                        last_pt = None;
                    }
                } else if started {
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, curve_color);
                    }
                    builder = PathBuilder::stroke(px(2.2));
                    started = false;
                    last_pt = None;
                }
                prev_raw = cur;
            }
            if started && let Ok(path) = builder.build() {
                window.paint_path(path, curve_color);
            }
        }
    }

    // 5. Highlighted root markers on the x-axis with clean halo ring (strictly inside viewport).
    if vp.kind == SceneKind::Curve2D {
        for rm in roots {
            if rm.x >= vp.x_min
                && rm.x <= vp.x_max
                && vp.y_min <= 0.0
                && vp.y_max >= 0.0
                && let Some((sx, sy)) = project_raw(rm.x, 0.0)
                && sx >= min_x + 4.0
                && sx <= max_x - 4.0
                && sy >= min_y + 4.0
                && sy <= max_y - 4.0
            {
                let halo = px(6.5);
                let halo_bounds = Bounds::new(
                    point(px(sx) - halo, px(sy) - halo),
                    size(halo * 2.0, halo * 2.0),
                );
                window.paint_quad(fill(halo_bounds, bg_color).corner_radii(halo));
                let r = px(4.5);
                let dot_bounds = Bounds::new(point(px(sx) - r, px(sy) - r), size(r * 2.0, r * 2.0));
                window.paint_quad(fill(dot_bounds, root_color).corner_radii(r));
            }
        }
    }
}

/// Converts a `mathrix-theme` normalized `[0.0, 1.0)` [`HslaColor`] directly into a GPUI [`Hsla`].
#[inline]
fn to_gpui(c: HslaColor) -> Hsla {
    hsla(c.h, c.s, c.l, c.a)
}

fn subscript_digit(n: usize) -> String {
    const SUBS: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];
    n.to_string()
        .chars()
        .map(|ch| ch.to_digit(10).map_or(ch, |d| SUBS[d as usize]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_gpui_preserves_normalized_hue_turns() {
        // Regression for audit-ui-ux #1: HslaColor.h is ALREADY in [0.0, 1.0), NOT degrees!
        let cobalt = HslaColor::new(0.635, 0.65, 0.48, 1.0);
        let converted = to_gpui(cobalt);
        assert!((converted.h - cobalt.h).abs() < 1e-6);
        assert!((converted.s - cobalt.s).abs() < 1e-6);
        assert!((converted.l - cobalt.l).abs() < 1e-6);
        assert!((converted.a - cobalt.a).abs() < 1e-6);
    }

    #[test]
    fn headless_curve2d_asymptote_roots_and_autofit_sample_cleanly() {
        let cfg_asym = PlotConfigDto {
            kind: SceneKind::Curve2D,
            expr: "1/(x - 1)".to_owned(),
            ..PlotConfigDto::default()
        };
        let (_, scene_asym) = sample_plot_config(&cfg_asym, Vec::new()).unwrap();
        assert!(scene_asym.polylines.polylines.len() >= 2);
        assert!(scene_asym.polylines.discontinuity_count >= 1);

        let cfg_quad = PlotConfigDto {
            kind: SceneKind::Curve2D,
            expr: "x^2 - 4*x + 2 = 0".to_owned(),
            ..PlotConfigDto::default()
        };
        let (_, scene_quad) = sample_plot_config(&cfg_quad, Vec::new()).unwrap();
        assert_eq!(scene_quad.polylines.roots.len(), 2);
        assert!((scene_quad.polylines.roots[0][0] - (2.0 - 2.0_f64.sqrt())).abs() < 1e-4);
        assert!((scene_quad.polylines.roots[1][0] - (2.0 + 2.0_f64.sqrt())).abs() < 1e-4);

        // Far root `x - 50 = 0` auto-fits viewport around x = 50!
        let cfg_far = PlotConfigDto {
            kind: SceneKind::Curve2D,
            expr: "x - 50 = 0".to_owned(),
            ..PlotConfigDto::default()
        };
        let (_, scene_far) = sample_plot_config(
            &cfg_far,
            vec![RootMarker {
                label: "x = 50".to_owned(),
                x: 50.0,
            }],
        )
        .unwrap();
        assert!(scene_far.viewport.x_min < 50.0 && scene_far.viewport.x_max > 50.0);

        // Unsupported SceneKind returns clean error instead of silently running Curve2D.
        let cfg_3d = PlotConfigDto {
            kind: SceneKind::Surface3D,
            expr: "x^2 + y^2".to_owned(),
            ..PlotConfigDto::default()
        };
        assert!(sample_plot_config(&cfg_3d, Vec::new()).is_err());
    }

    #[test]
    fn headless_polar2d_cardioid_rose_spiral_circle_and_rho_fn_forms_sample_cleanly() {
        for expr in [
            "r = 1 + cos(theta)",
            "r = cos(2*theta)",
            "r = theta",
            "r = 3",
            "r(theta) = 3",
            "ρ = 1 + cos(theta)",
            "ρ(theta) = 2*sin(theta)",
        ] {
            let cfg = PlotConfigDto {
                kind: SceneKind::Polar2D,
                expr: expr.to_owned(),
                ..PlotConfigDto::default()
            };
            let (_, scene) = sample_plot_config(&cfg, Vec::new())
                .unwrap_or_else(|e| panic!("failed polar `{expr}`: {e}"));
            assert!(
                !scene.polylines.polylines.is_empty(),
                "expected polylines for `{expr}`"
            );
        }
    }

    #[test]
    fn multi_curve_series_samples_cartesian_and_polar_and_isolates_errors() {
        let vp = PlotViewport::default();
        let specs = vec![
            PlotSeriesSpec {
                id: 1,
                expr: "sin(x)".to_owned(),
                kind: SceneKind::Curve2D,
                visible: true,
                color_index: 0,
                exact_roots: Vec::new(),
            },
            PlotSeriesSpec {
                id: 2,
                expr: "r = 1 + cos(theta)".to_owned(),
                kind: SceneKind::Polar2D,
                visible: true,
                color_index: 1,
                exact_roots: Vec::new(),
            },
            PlotSeriesSpec {
                id: 3,
                expr: "x^2".to_owned(),
                kind: SceneKind::Curve2D,
                visible: false,
                color_index: 2,
                exact_roots: Vec::new(),
            },
            PlotSeriesSpec {
                id: 4,
                expr: "((broken".to_owned(),
                kind: SceneKind::Curve2D,
                visible: true,
                color_index: 3,
                exact_roots: Vec::new(),
            },
        ];
        let res = sample_series_headless(&specs, &vp);
        assert_eq!(res.len(), 4);
        assert!(res[0].error.is_none() && !res[0].polylines.polylines.is_empty());
        assert!(res[1].error.is_none() && !res[1].polylines.polylines.is_empty());
        assert!(res[2].error.is_none() && res[2].polylines.polylines.is_empty());
        assert!(res[3].error.is_some());
    }
}
