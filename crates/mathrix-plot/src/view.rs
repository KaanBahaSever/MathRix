//! Interactive 120 FPS GPUI [`PlotView`] supporting `SceneKind::Curve2D` and `SceneKind::Polar2D`
//! (`MIT OR Apache-2.0`).

use std::f64::consts::TAU;
use std::sync::{Arc, Mutex};

use gpui::{
    Bounds, Context, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder,
    Pixels, Point, ScrollDelta, ScrollEvent, SharedString, Window, canvas, div, fill, hsla, point,
    prelude::*, px, size,
};
use mathrix_eval_vm::{PlotPolylines, Program, sample_curve_2d, sample_polar_2d};
use mathrix_ir::{
    AngleMode, Arena, EvalContext, ExprId, Func, Node, RelOp, SymbolId, SymbolTable, lower,
};
use mathrix_proto::{PlotConfigDto, SceneKind};
use mathrix_syntax::{ParseConfig, parse};
use mathrix_theme::{HslaColor, Theme};

use crate::viewport::{
    MAX_SPAN, POLAR_SPOKE_DEGREES, PlotViewport, format_tick_label, nice_ticks, polar_radii,
};

/// Default sampling resolution per frame (keeps 120 FPS interactive pan/zoom crisp and sub-ms).
const CURVE_SAMPLES: usize = 720;
const POLAR_SAMPLES: usize = 960;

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
            reset_label: "Reset view".to_owned(),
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
            Node::Integer(_) | Node::Rational(_) | Node::Constant(_) => {}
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
    exact_roots: Vec<RootMarker>,
    error_message: Option<String>,
    hover_world: Option<(f64, f64)>,
    drag_last: Option<Point<Pixels>>,
    canvas_bounds: Arc<Mutex<Bounds<Pixels>>>,
    labels: PlotLabels,
}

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
            exact_roots: Vec::new(),
            error_message: None,
            hover_world: None,
            drag_last: None,
            canvas_bounds: Arc::new(Mutex::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(360.0), px(360.0)),
            ))),
            labels: PlotLabels::default(),
        }
    }

    /// Updates localized UI strings from the host application.
    pub fn set_labels(&mut self, labels: PlotLabels, cx: &mut Context<'_, Self>) {
        self.labels = labels;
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

    /// Applies `cfg` together with optional exact solver [`RootMarker`] highlights.
    pub fn apply_config_with_roots(
        &mut self,
        cfg: &PlotConfigDto,
        exact_roots: Vec<RootMarker>,
        cx: &mut Context<'_, Self>,
    ) {
        self.expr_label.clone_from(&cfg.expr);
        self.hover_world = None;
        self.drag_last = None;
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
        if self.viewport.kind != SceneKind::Polar2D {
            self.resample();
        }
        cx.notify();
    }

    fn resample(&mut self) {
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

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, _w: &mut Window, cx: &mut Context<'_, Self>) {
        if ev.button == MouseButton::Left && self.program.is_some() {
            self.drag_last = Some(ev.position);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, _ev: &MouseUpEvent, _w: &mut Window, cx: &mut Context<'_, Self>) {
        if self.drag_last.take().is_some() {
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
                self.viewport.pan_pixels(dx, dy, w, h);
                self.drag_last = Some(ev.position);
                // Polar2D samples depend only on [theta_min, theta_max], never pan/zoom!
                if self.viewport.kind != SceneKind::Polar2D {
                    self.resample();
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
        if self.program.is_none() {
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
        self.viewport.zoom_at_local(factor, local_x, local_y, w, h);
        // Polar2D samples depend only on [theta_min, theta_max]; panning/zooming needs zero VM work!
        if self.viewport.kind != SceneKind::Polar2D {
            self.resample();
        }
        cx.notify();
    }

    fn combined_root_markers(&self) -> Vec<RootMarker> {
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
            .take(8)
            .enumerate()
            .map(|(i, &[x, _])| RootMarker {
                label: format!("{var}{} ≈ {:.4}", subscript_digit(i + 1), x),
                x,
            })
            .collect()
    }
}

impl Render for PlotView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let c = self.theme.colors;
        let curve_color = to_gpui(self.theme.plot[0]);
        let root_color = to_gpui(self.theme.plot[1]);
        let grid_color = to_gpui(c.border.with_alpha(0.55));
        let axis_color = to_gpui(c.muted.with_alpha(0.85));
        let crosshair_color = to_gpui(c.primary.with_alpha(0.35));
        let bg_color = to_gpui(c.card);

        let title = match self.viewport.kind {
            SceneKind::Polar2D => self.labels.title_polar.clone(),
            _ => self.labels.title_2d.clone(),
        };
        let reset_label = self.labels.reset_label.clone();
        let hover_text = self.hover_world.map_or_else(
            || match self.viewport.kind {
                SceneKind::Polar2D => match self.angle_mode {
                    AngleMode::Degree => format!(
                        "θ ∈ [{:.0}°, {:.0}°] · {}",
                        self.viewport.theta_min.to_degrees(),
                        self.viewport.theta_max.to_degrees(),
                        self.labels.hint_pan_zoom
                    ),
                    AngleMode::Radian => format!(
                        "θ ∈ [{:.2}, {:.2}] rad · {}",
                        self.viewport.theta_min, self.viewport.theta_max, self.labels.hint_pan_zoom
                    ),
                },
                _ => format!(
                    "x ∈ [{}, {}], y ∈ [{}, {}]",
                    format_tick_label(self.viewport.x_min),
                    format_tick_label(self.viewport.x_max),
                    format_tick_label(self.viewport.y_min),
                    format_tick_label(self.viewport.y_max)
                ),
            },
            |(wx, wy)| {
                self.viewport
                    .format_hover_with_angle(wx, wy, self.angle_mode)
            },
        );

        let roots = self.combined_root_markers();
        let root_chips = roots.clone();
        let viewport_snap = self.viewport.clone();
        let polylines_snap = Arc::clone(&self.polylines);
        let hover_snap = self.hover_world;
        let bounds_sink = Arc::clone(&self.canvas_bounds);
        let has_plot = self.program.is_some();

        // Share ONE tick list per axis between painted gridlines and pixel-positioned tick labels!
        let x_ticks = Arc::new(nice_ticks(self.viewport.x_min, self.viewport.x_max, 7));
        let y_ticks = Arc::new(nice_ticks(self.viewport.y_min, self.viewport.y_max, 7));
        let x_ticks_paint = Arc::clone(&x_ticks);
        let y_ticks_paint = Arc::clone(&y_ticks);

        let rect = self.canvas_rect();
        let canvas_w = f32::from(rect.size.width).max(1.0);
        let canvas_h = f32::from(rect.size.height).max(1.0);

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(to_gpui(c.sidebar))
            .border_l_1()
            .border_color(to_gpui(c.border))
            // Header strip: title + expression badge + Reset view button
            .child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(to_gpui(c.border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(to_gpui(c.text))
                                    .child(title),
                            )
                            .when(!self.expr_label.is_empty(), |row| {
                                row.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(to_gpui(c.card))
                                        .border_1()
                                        .border_color(to_gpui(c.border))
                                        .text_size(px(11.0))
                                        .text_color(to_gpui(self.theme.math.exact))
                                        .child(self.expr_label.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("plot-reset-btn")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .bg(to_gpui(c.card))
                            .border_1()
                            .border_color(to_gpui(c.border))
                            .text_size(px(11.0))
                            .text_color(to_gpui(c.muted))
                            .on_click(cx.listener(|this, _, _, cx| this.reset_view(cx)))
                            .child(reset_label),
                    ),
            )
            // Interactive GPU Canvas Area
            .child(
                div()
                    .id("plot-canvas-container")
                    .flex_1()
                    .w_full()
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
                                    paint_plot_scene(
                                        window,
                                        bounds,
                                        &viewport_snap,
                                        &polylines_snap,
                                        &x_ticks_paint,
                                        &y_ticks_paint,
                                        &roots,
                                        hover_snap,
                                        grid_color,
                                        axis_color,
                                        curve_color,
                                        root_color,
                                        crosshair_color,
                                    );
                                },
                            )
                            .size_full(),
                        )
                    })
                    // Pixel-accurate Cartesian tick labels aligned directly with gridlines!
                    .when(
                        has_plot && self.viewport.kind == SceneKind::Curve2D,
                        |container| {
                            let mut x_positioned: Vec<(f32, String)> = Vec::new();
                            let mut last_x_px = f32::NEG_INFINITY;
                            for &tx in x_ticks.iter() {
                                let (lx, _) =
                                    self.viewport.world_to_local(tx, 0.0, canvas_w, canvas_h);
                                if lx.is_finite()
                                    && lx >= 26.0
                                    && lx <= canvas_w - 22.0
                                    && (lx - last_x_px) >= 34.0
                                {
                                    x_positioned.push((lx, format_tick_label(tx)));
                                    last_x_px = lx;
                                }
                            }
                            let mut y_positioned: Vec<(f32, String)> = Vec::new();
                            let mut last_y_px = f32::NEG_INFINITY;
                            for &ty in y_ticks.iter().rev() {
                                let (_, ly) =
                                    self.viewport.world_to_local(0.0, ty, canvas_w, canvas_h);
                                if ly.is_finite()
                                    && ly >= 10.0
                                    && ly <= canvas_h - 24.0
                                    && (ly - last_y_px) >= 18.0
                                {
                                    y_positioned.push((ly, format_tick_label(ty)));
                                    last_y_px = ly;
                                }
                            }
                            container
                                .children(x_positioned.into_iter().map(|(lx, lbl)| {
                                    div()
                                        .absolute()
                                        .bottom(px(4.0))
                                        .left(px((lx - 16.0).max(0.0)))
                                        .w(px(32.0))
                                        .flex()
                                        .justify_center()
                                        .text_size(px(10.0))
                                        .text_color(to_gpui(c.muted))
                                        .child(lbl)
                                }))
                                .children(y_positioned.into_iter().map(|(ly, lbl)| {
                                    div()
                                        .absolute()
                                        .left(px(4.0))
                                        .top(px((ly - 7.0).max(0.0)))
                                        .text_size(px(10.0))
                                        .text_color(to_gpui(c.muted))
                                        .child(lbl)
                                }))
                        },
                    )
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
                                .p(px(20.0))
                                .text_size(px(13.0))
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            )
            // Optional detected/exact roots badge row
            .when(!root_chips.is_empty(), |col| {
                col.child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
                        .border_t_1()
                        .border_color(to_gpui(c.border))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .children(root_chips.into_iter().enumerate().map(|(i, rm)| {
                            div()
                                .id((SharedString::from("plot-root-chip"), i))
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded_full()
                                .bg(to_gpui(c.card))
                                .border_1()
                                .border_color(root_color)
                                .text_size(px(11.0))
                                .text_color(to_gpui(c.text))
                                .child(rm.label)
                        })),
                )
            })
            // Footer: Live hover coordinates `(x, y)` or Polar `(r, θ) · (x, y)`
            .child(
                div()
                    .px(px(12.0))
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(to_gpui(c.border))
                    .text_size(px(11.0))
                    .text_color(to_gpui(c.muted))
                    .child(hover_text),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_plot_scene(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    vp: &PlotViewport,
    polylines: &PlotPolylines,
    x_ticks: &[f64],
    y_ticks: &[f64],
    roots: &[RootMarker],
    hover_world: Option<(f64, f64)>,
    grid_color: Hsla,
    axis_color: Hsla,
    curve_color: Hsla,
    root_color: Hsla,
    crosshair_color: Hsla,
) {
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);

    let to_screen = |wx: f64, wy: f64| -> Option<Point<Pixels>> {
        if !(wx.is_finite() && wy.is_finite()) {
            return None;
        }
        let (lx, ly) = vp.world_to_local(wx, wy, w, h);
        let sx = ox + lx;
        let sy = oy + ly;
        if sx.is_finite() && sy.is_finite() && sx.abs() < 1e7 && sy.abs() < 1e7 {
            Some(point(px(sx), px(sy)))
        } else {
            None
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
        for r in polar_radii(max_r, 5) {
            let mut ring = PathBuilder::stroke(px(1.0));
            let steps = 72usize;
            let mut started = false;
            for i in 0..=steps {
                let ang = TAU * (i as f64) / (steps as f64);
                if let Some(pt) = to_screen(r * ang.cos(), r * ang.sin()) {
                    if started {
                        ring.line_to(pt);
                    } else {
                        ring.move_to(pt);
                        started = true;
                    }
                }
            }
            if started && let Ok(path) = ring.build() {
                window.paint_path(path, grid_color);
            }
        }

        // Angular spoke rays (0°, 30°, 45°, 60°, ..., 330°).
        if let Some(center) = to_screen(0.0, 0.0) {
            for &deg in POLAR_SPOKE_DEGREES {
                let rad = deg.to_radians();
                if let Some(tip) = to_screen(spoke_r * rad.cos(), spoke_r * rad.sin()) {
                    let mut spoke = PathBuilder::stroke(px(1.0));
                    spoke.move_to(center);
                    spoke.line_to(tip);
                    if let Ok(path) = spoke.build() {
                        window.paint_path(path, grid_color);
                    }
                }
            }
        }
    } else {
        for &tx in x_ticks {
            if let (Some(p0), Some(p1)) = (to_screen(tx, vp.y_min), to_screen(tx, vp.y_max)) {
                let mut line = PathBuilder::stroke(px(1.0));
                line.move_to(p0);
                line.line_to(p1);
                if let Ok(path) = line.build() {
                    window.paint_path(path, grid_color);
                }
            }
        }
        for &ty in y_ticks {
            if let (Some(p0), Some(p1)) = (to_screen(vp.x_min, ty), to_screen(vp.x_max, ty)) {
                let mut line = PathBuilder::stroke(px(1.0));
                line.move_to(p0);
                line.line_to(p1);
                if let Ok(path) = line.build() {
                    window.paint_path(path, grid_color);
                }
            }
        }
    }

    // 2. Principal X and Y axes through the origin (0, 0).
    if vp.y_min <= 0.0
        && vp.y_max >= 0.0
        && let (Some(p0), Some(p1)) = (to_screen(vp.x_min, 0.0), to_screen(vp.x_max, 0.0))
    {
        let mut x_axis = PathBuilder::stroke(px(1.5));
        x_axis.move_to(p0);
        x_axis.line_to(p1);
        if let Ok(path) = x_axis.build() {
            window.paint_path(path, axis_color);
        }
    }
    if vp.x_min <= 0.0
        && vp.x_max >= 0.0
        && let (Some(p0), Some(p1)) = (to_screen(0.0, vp.y_min), to_screen(0.0, vp.y_max))
    {
        let mut y_axis = PathBuilder::stroke(px(1.5));
        y_axis.move_to(p0);
        y_axis.line_to(p1);
        if let Ok(path) = y_axis.build() {
            window.paint_path(path, axis_color);
        }
    }

    // 3. Hover crosshair hairlines.
    if let Some((hx, hy)) = hover_world
        && let Some(hp) = to_screen(hx, hy)
    {
        let mut v_line = PathBuilder::stroke(px(1.0));
        v_line.move_to(point(hp.x, px(oy)));
        v_line.line_to(point(hp.x, px(oy + h)));
        if let Ok(path) = v_line.build() {
            window.paint_path(path, crosshair_color);
        }
        let mut h_line = PathBuilder::stroke(px(1.0));
        h_line.move_to(point(px(ox), hp.y));
        h_line.line_to(point(px(ox + w), hp.y));
        if let Ok(path) = h_line.build() {
            window.paint_path(path, crosshair_color);
        }
    }

    // 4. Asymptote-safe disconnected polylines — split cleanly on any non-finite point!
    for seg in &polylines.polylines {
        if seg.len() < 2 {
            continue;
        }
        let mut builder = PathBuilder::stroke(px(2.2));
        let mut started = false;
        for &[wx, wy] in seg {
            if let Some(pt) = to_screen(wx, wy) {
                if started {
                    builder.line_to(pt);
                } else {
                    builder.move_to(pt);
                    started = true;
                }
            } else if started {
                if let Ok(path) = builder.build() {
                    window.paint_path(path, curve_color);
                }
                builder = PathBuilder::stroke(px(2.2));
                started = false;
            }
        }
        if started && let Ok(path) = builder.build() {
            window.paint_path(path, curve_color);
        }
    }

    // 5. Highlighted root markers on the x-axis (for `Curve2D`).
    if vp.kind == SceneKind::Curve2D {
        for rm in roots {
            if rm.x >= vp.x_min
                && rm.x <= vp.x_max
                && vp.y_min <= 0.0
                && vp.y_max >= 0.0
                && let Some(p) = to_screen(rm.x, 0.0)
            {
                let r = px(4.5);
                let dot_bounds = Bounds::new(point(p.x - r, p.y - r), size(r * 2.0, r * 2.0));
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
}
