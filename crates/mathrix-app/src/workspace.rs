//! Main MathRix 120 FPS GPUI workspace view (Sprint 2).
//!
//! Layout strictly enforces the K10 clean-UX design (`01-brand-and-design-system.md`,
//! `02-ui-and-2d-editor.md`, ADR-0008, ADR-0009):
//! - **42 px Top Bar**: Porcelain M-Saddle mark, `Ctrl+K` Command Palette trigger, optional
//!   one-click `Update all` button when cells become stale, `ℝ/ℂ`, `Deg/Rad`, `Exact+Dec`,
//!   `EN/TR`, and 6-palette Theme switcher (`Defter`, `Gökyüzü`, `Prizma` × Light/Dark).
//! - **Warm Welcome State** with 4 clickable starter cards (`sqrt(8) + 2`,
//!   `diff(x^3 * sin(x), x)`, `r = 1 + cos(theta)`, `2^(2^30)`).
//! - **Non-Reactive Worksheet Stream**: preserved immutable input cards, `<1 ms` contextual
//!   smart chips (`1 primary + <=3 secondary + More`), connected Solution Cards with 3 px
//!   primary accent stripe, expandable EN/TR steps, calm degree-calculus hint chip, and
//!   150 ms-delayed progress indicator + real `Cancel` (`Esc`) backed by isolated worker hard-kill.
//! - **Bottom Expression Input Bar** with native IME [`ExprInput`] and decimal separator toggle
//!   (`Auto / . / ,`).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, SharedString, Subscription, Window,
    actions, div, prelude::*, px,
};
use mathrix_classify::{ChipAction, ChipSpec, Classification, classify, detect_polar_curve};
use mathrix_ir::{AngleMode, DomainMode};
use mathrix_proto::{
    AngleDto, DomainDto, ErrorDto, ErrorKind, EvalOpts, GoalDto, LangDto, RequestBody, ResultDto,
    StepLevelDto,
};
use mathrix_syntax::{DecimalMark, ParseConfig, parse};
use mathrix_theme::{Theme, ThemeId, ThemeMode, ThemeSpec};

use crate::i18n::{UiLocale, fold_turkish_search};
use crate::input::{ExprInput, InputEvent, InputPalette};
use crate::theme_adapter::{AppTheme, to_gpui};
use crate::worker_bridge::WorkerBridge;

actions!(mathrix_workspace, [OpenCommandPalette, CancelActiveJob]);

/// Registers workspace-level shortcuts (`Ctrl+K` / `Cmd+K` palette, `Esc` cancel).
pub(crate) fn bind_workspace_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-k", OpenCommandPalette, None),
        KeyBinding::new("cmd-k", OpenCommandPalette, None),
        KeyBinding::new("escape", CancelActiveJob, None),
    ]);
}

/// Output display mode toggled in the 42 px top bar.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum OutputFormat {
    #[default]
    Dual,
    ExactOnly,
    DecimalOnly,
}

impl OutputFormat {
    const fn next(self) -> Self {
        match self {
            Self::Dual => Self::ExactOnly,
            Self::ExactOnly => Self::DecimalOnly,
            Self::DecimalOnly => Self::Dual,
        }
    }
}

/// User decimal separator mode (`Auto | Dot | Comma`, ADR-0008).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum DecimalSetting {
    #[default]
    Auto,
    Dot,
    Comma,
}

impl DecimalSetting {
    const fn next(self) -> Self {
        match self {
            Self::Auto => Self::Dot,
            Self::Dot => Self::Comma,
            Self::Comma => Self::Auto,
        }
    }

    const fn resolved_mark(self, lang: LangDto) -> DecimalMark {
        match self {
            Self::Auto => match lang {
                LangDto::Tr => DecimalMark::Comma,
                LangDto::En => DecimalMark::Dot,
            },
            Self::Dot => DecimalMark::Dot,
            Self::Comma => DecimalMark::Comma,
        }
    }

    const fn short_label(self, lang: LangDto) -> &'static str {
        match self {
            Self::Auto => match lang {
                LangDto::Tr => "Auto (,)",
                LangDto::En => "Auto (.)",
            },
            Self::Dot => "Dot (.)",
            Self::Comma => "Comma (,)",
        }
    }
}

#[derive(Clone, Debug)]
struct SolutionEntry {
    action_label: String,
    result: Result<ResultDto, ErrorDto>,
    steps_expanded: bool,
}

#[derive(Clone, Debug)]
enum CellStatus {
    Idle,
    Running {
        show_progress: bool,
        cancel_flag: Arc<AtomicBool>,
    },
    Done,
    Cancelled,
}

#[derive(Clone, Debug)]
struct WorksheetCell {
    id: u64,
    input_raw: String,
    input_canonical: String,
    classification: Classification,
    solutions: Vec<SolutionEntry>,
    status: CellStatus,
    stale: bool,
    overflow_open: bool,
    last_action: Option<ChipAction>,
}

/// Root GPUI view for the MathRix desktop window.
pub(crate) struct MathrixWorkspace {
    focus_handle: FocusHandle,
    input: Entity<ExprInput>,
    palette_input: Entity<ExprInput>,
    _subscriptions: Vec<Subscription>,
    bridge: WorkerBridge,
    cells: Vec<WorksheetCell>,
    next_cell_id: u64,
    // Desktop UI defaults per ADR-0008: Real + Degree + Dual output.
    domain: DomainDto,
    angle: AngleDto,
    output_format: OutputFormat,
    decimal_setting: DecimalSetting,
    lang: LangDto,
    locale: UiLocale,
    palette_open: bool,
    palette_query: String,
}

impl Focusable for MathrixWorkspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MathrixWorkspace {
    /// Constructs a new empty MathRix workspace focused on the bottom expression input.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let lang = LangDto::En;
        let locale = UiLocale::load(lang);
        let theme = cx.global::<AppTheme>().theme.clone();
        let input_palette = make_input_palette(&theme);

        let placeholder = locale
            .get(
                "cell.input_placeholder",
                "Enter a mathematical expression, equation, or set...",
            )
            .to_owned();
        let input = cx.new(|cx| ExprInput::new(placeholder, input_palette, cx));

        let palette_placeholder = locale
            .get(
                "topbar.command_palette",
                "Command Palette — type an expression, theme, or action...",
            )
            .to_owned();
        let palette_input = cx.new(|cx| ExprInput::new(palette_placeholder, input_palette, cx));

        let sub_input = cx.subscribe_in(&input, window, Self::on_input_event);
        let sub_palette = cx.subscribe_in(&palette_input, window, Self::on_palette_input_event);

        Self {
            focus_handle: cx.focus_handle(),
            input,
            palette_input,
            _subscriptions: vec![sub_input, sub_palette],
            bridge: WorkerBridge::new(),
            cells: Vec::new(),
            next_cell_id: 1,
            domain: DomainDto::Real,
            angle: AngleDto::Deg,
            output_format: OutputFormat::Dual,
            decimal_setting: DecimalSetting::Auto,
            lang,
            locale,
            palette_open: false,
            palette_query: String::new(),
        }
    }

    /// Returns the bottom expression input entity so window startup can focus it immediately.
    pub(crate) fn input_entity(&self) -> Entity<ExprInput> {
        self.input.clone()
    }

    fn on_input_event(
        &mut self,
        _: &Entity<ExprInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            InputEvent::Submit(raw) => {
                self.submit_expression(raw, window, cx);
            }
            InputEvent::Cancel => {
                self.cancel_or_close(window, cx);
            }
            InputEvent::Changed(_) => {}
        }
    }

    fn on_palette_input_event(
        &mut self,
        _: &Entity<ExprInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            InputEvent::Changed(q) => {
                self.palette_query.clone_from(q);
                cx.notify();
            }
            InputEvent::Submit(_) => {
                let items = self.filtered_palette_items();
                if let Some(first) = items.into_iter().next() {
                    self.execute_palette_cmd(first.cmd, window, cx);
                }
            }
            InputEvent::Cancel => {
                self.palette_open = false;
                window.focus(&self.input.focus_handle(cx), cx);
                cx.notify();
            }
        }
    }

    fn on_open_palette(
        &mut self,
        _: &OpenCommandPalette,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.toggle_palette(window, cx);
    }

    fn on_cancel_action(
        &mut self,
        _: &CancelActiveJob,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.cancel_or_close(window, cx);
    }

    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.palette_query.clear();
            self.palette_input.update(cx, |inp, cx| {
                inp.clear(window, cx);
            });
            window.focus(&self.palette_input.focus_handle(cx), cx);
        } else {
            window.focus(&self.input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn cancel_or_close(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.palette_open {
            self.palette_open = false;
            window.focus(&self.input.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        if self.bridge.cancel_active() {
            for cell in &mut self.cells {
                if let CellStatus::Running { cancel_flag, .. } = &cell.status {
                    cancel_flag.store(true, std::sync::atomic::Ordering::Release);
                    cell.status = CellStatus::Cancelled;
                }
            }
            cx.notify();
        }
    }

    fn sync_input_appearances(&self, cx: &mut Context<'_, Self>) {
        let theme = cx.global::<AppTheme>().theme.clone();
        let pal = make_input_palette(&theme);
        let placeholder = self
            .locale
            .get(
                "cell.input_placeholder",
                "Enter a mathematical expression, equation, or set...",
            )
            .to_owned();
        let pal_placeholder = self
            .locale
            .get(
                "topbar.command_palette",
                "Command Palette — search operations, templates, themes...",
            )
            .to_owned();

        self.input.update(cx, |inp, cx| {
            inp.set_appearance(pal, placeholder, cx);
        });
        self.palette_input.update(cx, |inp, cx| {
            inp.set_appearance(pal, pal_placeholder, cx);
        });
    }

    fn mark_cells_stale(&mut self) {
        for cell in &mut self.cells {
            if !cell.solutions.is_empty() {
                cell.stale = true;
            }
        }
    }

    fn has_stale_cells(&self) -> bool {
        self.cells.iter().any(|c| c.stale)
    }

    fn toggle_domain(&mut self, cx: &mut Context<'_, Self>) {
        self.domain = match self.domain {
            DomainDto::Real => DomainDto::Complex,
            DomainDto::Complex => DomainDto::Real,
        };
        self.mark_cells_stale();
        cx.notify();
    }

    fn toggle_angle(&mut self, cx: &mut Context<'_, Self>) {
        self.angle = match self.angle {
            AngleDto::Deg => AngleDto::Rad,
            AngleDto::Rad => AngleDto::Deg,
        };
        self.mark_cells_stale();
        cx.notify();
    }

    fn switch_to_radians_and_rerun(&mut self, cell_id: u64, cx: &mut Context<'_, Self>) {
        self.angle = AngleDto::Rad;
        let action = self
            .cells
            .iter()
            .find(|c| c.id == cell_id)
            .and_then(|c| c.last_action.clone())
            .unwrap_or(ChipAction::Evaluate);
        self.dispatch_cell_action(cell_id, &action, cx);
    }

    fn toggle_language(&mut self, cx: &mut Context<'_, Self>) {
        self.lang = match self.lang {
            LangDto::En => LangDto::Tr,
            LangDto::Tr => LangDto::En,
        };
        self.locale = UiLocale::load(self.lang);
        self.sync_input_appearances(cx);
        cx.notify();
    }

    fn cycle_theme(&mut self, cx: &mut Context<'_, Self>) {
        cx.update_global::<AppTheme, _>(|t, _| t.cycle_next());
        self.sync_input_appearances(cx);
        cx.notify();
    }

    fn set_theme(&mut self, spec: ThemeSpec, cx: &mut Context<'_, Self>) {
        cx.update_global::<AppTheme, _>(|t, _| t.set_spec(spec));
        self.sync_input_appearances(cx);
        cx.notify();
    }

    fn update_all_stale(&mut self, cx: &mut Context<'_, Self>) {
        let targets: Vec<(u64, ChipAction)> = self
            .cells
            .iter()
            .filter(|c| c.stale)
            .map(|c| (c.id, c.last_action.clone().unwrap_or(ChipAction::Evaluate)))
            .collect();
        for (id, action) in targets {
            self.dispatch_cell_action(id, &action, cx);
        }
    }

    fn submit_expression(&mut self, raw: &str, window: &Window, cx: &mut Context<'_, Self>) {
        let trimmed = raw.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }

        let mark = self.decimal_setting.resolved_mark(self.lang);
        let cfg = ParseConfig { decimal: mark };
        let parsed = parse(&trimmed, &cfg);
        let classification = classify(&parsed.ast);
        let canonical = normalize_input_to_dot(&trimmed, mark);

        let cell_id = self.next_cell_id;
        self.next_cell_id += 1;

        let default_action = choose_default_runnable_action(&classification);

        self.cells.push(WorksheetCell {
            id: cell_id,
            input_raw: trimmed,
            input_canonical: canonical,
            classification,
            solutions: Vec::new(),
            status: CellStatus::Idle,
            stale: false,
            overflow_open: false,
            last_action: Some(default_action.clone()),
        });

        self.input.update(cx, |inp, cx| {
            inp.clear(window, cx);
        });

        self.dispatch_cell_action(cell_id, &default_action, cx);
        cx.notify();
    }

    fn dispatch_cell_action(
        &mut self,
        cell_id: u64,
        action: &ChipAction,
        cx: &mut Context<'_, Self>,
    ) {
        if matches!(action, ChipAction::SwitchToRadians) {
            self.switch_to_radians_and_rerun(cell_id, cx);
            return;
        }
        if matches!(action, ChipAction::ComputeInComplex) {
            self.domain = DomainDto::Complex;
            self.dispatch_cell_action(cell_id, &ChipAction::Evaluate, cx);
            return;
        }

        let action_label = self.format_action_title(action);
        let Some(cell) = self.cells.iter_mut().find(|c| c.id == cell_id) else {
            return;
        };

        let canonical = cell.input_canonical.clone();

        let opts = EvalOpts {
            digits: 20,
            steps: StepLevelDto::Student,
            angle: self.angle,
            domain: self.domain,
            lang: self.lang,
            goal: match action {
                ChipAction::Expand => GoalDto::Expand,
                _ => GoalDto::Auto,
            },
        };

        let body = match build_request_body(&canonical, action, opts) {
            Ok(b) => b,
            Err(note) => {
                cell.solutions.push(SolutionEntry {
                    action_label,
                    result: Err(ErrorDto {
                        kind: ErrorKind::Unsupported,
                        message: note,
                        span: None,
                    }),
                    steps_expanded: false,
                });
                cell.status = CellStatus::Done;
                cell.stale = false;
                cx.notify();
                return;
            }
        };

        let cancel_flag = Arc::new(AtomicBool::new(false));
        cell.status = CellStatus::Running {
            show_progress: false,
            cancel_flag: Arc::clone(&cancel_flag),
        };
        cell.stale = false;
        cell.last_action = Some(action.clone());
        cx.notify();

        // 150 ms delayed progress threshold (ADR-0006 / 02-ui §2.4): fast jobs never flicker!
        let timer_cancel = Arc::clone(&cancel_flag);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(cell) = ws.cells.iter_mut().find(|c| c.id == cell_id)
                    && let CellStatus::Running {
                        show_progress,
                        cancel_flag,
                    } = &mut cell.status
                    && Arc::ptr_eq(cancel_flag, &timer_cancel)
                {
                    *show_progress = true;
                    cx.notify();
                }
            });
        })
        .detach();

        // Dispatch MXP1 worker execution on GPUI's background executor.
        let bridge = self.bridge.clone();
        let job_cancel = Arc::clone(&cancel_flag);
        cx.spawn(async move |this, cx| {
            let resp = cx
                .background_executor()
                .spawn(async move { bridge.run_blocking(body, &job_cancel) })
                .await;

            let _ = this.update(cx, |ws, cx| {
                if let Some(cell) = ws.cells.iter_mut().find(|c| c.id == cell_id) {
                    let was_cancelled = matches!(
                        &resp.result,
                        Err(ErrorDto {
                            kind: ErrorKind::Cancelled,
                            ..
                        })
                    );
                    if was_cancelled {
                        cell.status = CellStatus::Cancelled;
                    } else {
                        cell.solutions.push(SolutionEntry {
                            action_label,
                            result: resp.result,
                            steps_expanded: false,
                        });
                        cell.status = CellStatus::Done;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn format_chip_label(&self, chip: &ChipSpec) -> String {
        let raw = self.locale.chip_label(chip.label_key, chip.label_key);
        if let Some(arg) = &chip.label_arg {
            raw.replace("{var}", arg)
        } else {
            raw.to_owned()
        }
    }

    fn format_action_title(&self, action: &ChipAction) -> String {
        match action {
            ChipAction::Evaluate => self.locale.get("chips.evaluate", "Evaluate").to_owned(),
            ChipAction::Simplify => self.locale.get("chips.simplify", "Simplify").to_owned(),
            ChipAction::Expand => self.locale.get("chips.expand", "Expand").to_owned(),
            ChipAction::Decimal => self.locale.get("chips.decimal", "Decimal").to_owned(),
            ChipAction::Differentiate { var } => self
                .locale
                .get("chips.differentiate_wrt", "Diff d/d{var}")
                .replace("{var}", var),
            ChipAction::PolarSlope { .. } => self
                .locale
                .get("chips.polar_slope", "Slope dy/dx")
                .to_owned(),
            ChipAction::PlotPolar2D { .. } => {
                self.locale.get("chips.polar_plot", "Plot Polar").to_owned()
            }
            ChipAction::Plot2D { .. } => self.locale.get("chips.plot_2d", "Plot 2D").to_owned(),
            ChipAction::Solve { var } => self
                .locale
                .get("chips.solve_for", "Solve for {var}")
                .replace("{var}", var),
            _ => format!("{action:?}"),
        }
    }

    fn filtered_palette_items(&self) -> Vec<PaletteItem> {
        let is_tr = self.lang == LangDto::Tr;
        let all = vec![
            PaletteItem {
                title: if is_tr {
                    "Türev al: diff(x^3 * sin(x), x)".to_owned()
                } else {
                    "Differentiate: diff(x^3 * sin(x), x)".to_owned()
                },
                hint: "Calculus".to_owned(),
                cmd: PaletteCmd::RunExpr("diff(x^3 * sin(x), x)".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Kutupsal kardioid: r = 1 + cos(theta)".to_owned()
                } else {
                    "Polar cardioid: r = 1 + cos(theta)".to_owned()
                },
                hint: "Polar2D".to_owned(),
                cmd: PaletteCmd::RunExpr("r = 1 + cos(theta)".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Köklü sadeleştirme: sqrt(8) + 2".to_owned()
                } else {
                    "Simplify radical: sqrt(8) + 2".to_owned()
                },
                hint: "Exact + 20d".to_owned(),
                cmd: PaletteCmd::RunExpr("sqrt(8) + 2".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Dev kuvvet koruması: 2^(2^30)".to_owned()
                } else {
                    "Huge power guard: 2^(2^30)".to_owned()
                },
                hint: "Zero OOM".to_owned(),
                cmd: PaletteCmd::RunExpr("2^(2^30)".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Açı modunu değiştir (Derece / Radyan)".to_owned()
                } else {
                    "Toggle Angle Mode (Deg / Rad)".to_owned()
                },
                hint: "Mode".to_owned(),
                cmd: PaletteCmd::ToggleAngle,
            },
            PaletteItem {
                title: if is_tr {
                    "Sayı kümesini değiştir (ℝ Reel / ℂ Kompleks)".to_owned()
                } else {
                    "Toggle Domain (ℝ Real / ℂ Complex)".to_owned()
                },
                hint: "Mode".to_owned(),
                cmd: PaletteCmd::ToggleDomain,
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Defter (Açık)".to_owned()
                } else {
                    "Theme: Notebook (Light)".to_owned()
                },
                hint: "Theme".to_owned(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Defter, ThemeMode::Light)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Gece Defteri (Koyu)".to_owned()
                } else {
                    "Theme: Night Notebook (Dark)".to_owned()
                },
                hint: "Theme".to_owned(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Defter, ThemeMode::Dark)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Gökyüzü (Açık)".to_owned()
                } else {
                    "Theme: Sky (Light)".to_owned()
                },
                hint: "Theme".to_owned(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Gokyuzu, ThemeMode::Light)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Gece Gökyüzü (Koyu)".to_owned()
                } else {
                    "Theme: Night Sky (Dark)".to_owned()
                },
                hint: "Theme".to_owned(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Gokyuzu, ThemeMode::Dark)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Prizma (Açık)".to_owned()
                } else {
                    "Theme: Prism (Light)".to_owned()
                },
                hint: "Theme".to_owned(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Prizma, ThemeMode::Light)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Gece Prizması (Koyu)".to_owned()
                } else {
                    "Theme: Night Prism (Dark)".to_owned()
                },
                hint: "Theme".to_owned(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Prizma, ThemeMode::Dark)),
            },
        ];

        let q = fold_turkish_search(self.palette_query.trim());
        if q.is_empty() {
            return all;
        }
        all.into_iter()
            .filter(|item| {
                fold_turkish_search(&item.title).contains(&q)
                    || fold_turkish_search(&item.hint).contains(&q)
            })
            .collect()
    }

    fn execute_palette_cmd(
        &mut self,
        cmd: PaletteCmd,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.palette_open = false;
        match cmd {
            PaletteCmd::RunExpr(expr) => self.submit_expression(&expr, window, cx),
            PaletteCmd::ToggleAngle => self.toggle_angle(cx),
            PaletteCmd::ToggleDomain => self.toggle_domain(cx),
            PaletteCmd::SetTheme(spec) => self.set_theme(spec, cx),
        }
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn render_top_bar(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let is_tr = self.lang == LangDto::Tr;
        let c = theme.colors;
        let palette_label = self.locale.get("topbar.command_palette", "Command Palette");
        let domain_label = match self.domain {
            DomainDto::Real => self.locale.get("topbar.domain_real", "ℝ Real"),
            DomainDto::Complex => self.locale.get("topbar.domain_complex", "ℂ Complex"),
        };
        let angle_label = match self.angle {
            AngleDto::Deg => self.locale.get("topbar.angle_deg", "Deg (°)"),
            AngleDto::Rad => self.locale.get("topbar.angle_rad", "Rad"),
        };
        let fmt_label = match self.output_format {
            OutputFormat::Dual => self.locale.get("topbar.format_dual", "Exact + Decimal"),
            OutputFormat::ExactOnly => self.locale.get("topbar.format_exact", "Exact Only"),
            OutputFormat::DecimalOnly => self.locale.get("topbar.format_decimal", "Decimal Only"),
        };
        let lang_label = match self.lang {
            LangDto::En => "EN",
            LangDto::Tr => "TR",
        };
        let theme_name = theme.localized_name(is_tr).to_owned();
        let show_update_all = self.has_stale_cells();
        let update_all_label = self
            .locale
            .get("topbar.update_all", "Update all")
            .to_owned();

        div()
            .h(px(42.0))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px(px(14.0))
            .bg(to_gpui(c.sidebar))
            .border_b_1()
            .border_color(to_gpui(c.border))
            // Left: Porcelain M-Saddle brand badge + MathRix title
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(24.0))
                            .h(px(24.0))
                            .rounded(px(6.0))
                            .bg(to_gpui(c.primary))
                            .flex()
                            .items_center()
                            .justify_center()
                            .relative()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(to_gpui(c.chip_primary_text))
                                    .child("M"),
                            )
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(to_gpui(c.secondary))
                                    .absolute()
                                    .top(px(2.0))
                                    .right(px(2.0)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(to_gpui(c.text))
                            .child("MathRix"),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(to_gpui(c.bg))
                            .text_size(px(11.0))
                            .text_color(to_gpui(c.muted))
                            .child(self.locale.get("topbar.view_worksheet", "Worksheet").to_owned()),
                    ),
            )
            // Center: Calm Ctrl+K Command Palette trigger
            .child(
                div()
                    .id("topbar-cmd-palette")
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(4.0))
                    .rounded(px(8.0))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .text_size(px(12.0))
                    .text_color(to_gpui(c.muted))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx)))
                    .child(palette_label.to_owned())
                    .child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(to_gpui(c.bg))
                            .text_size(px(10.0))
                            .text_color(to_gpui(c.muted))
                            .child("Ctrl+K"),
                    ),
            )
            // Right: Mode toggles (Update all, ℝ/ℂ, Deg/Rad, Exact+Dec, EN/TR, Theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when(show_update_all, |row| {
                        row.child(
                            div()
                                .id("btn-update-all")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(8.0))
                                .bg(to_gpui(c.chip_primary_bg))
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(to_gpui(c.chip_primary_text))
                                .on_click(cx.listener(|this, _, _, cx| this.update_all_stale(cx)))
                                .child(update_all_label),
                        )
                    })
                    .child(top_pill("btn-domain", domain_label.to_owned(), &c).on_click(
                        cx.listener(|this, _, _, cx| this.toggle_domain(cx)),
                    ))
                    .child(top_pill("btn-angle", angle_label.to_owned(), &c).on_click(
                        cx.listener(|this, _, _, cx| this.toggle_angle(cx)),
                    ))
                    .child(top_pill("btn-format", fmt_label.to_owned(), &c).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.output_format = this.output_format.next();
                            cx.notify();
                        }),
                    ))
                    .child(top_pill("btn-lang", lang_label.to_owned(), &c).on_click(
                        cx.listener(|this, _, _, cx| this.toggle_language(cx)),
                    ))
                    .child(top_pill("btn-theme", theme_name, &c).on_click(
                        cx.listener(|this, _, _, cx| this.cycle_theme(cx)),
                    )),
            )
    }

    fn render_welcome(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let title = self
            .locale
            .get("welcome.title", "Type anything or pick an example")
            .to_owned();
        let subtitle = self
            .locale
            .get(
                "welcome.subtitle",
                "Exact symbolic answers, guaranteed decimal digits, and interactive graphs — 100% local.",
            )
            .to_owned();

        let starters: [(&str, &str, &str); 4] = if is_tr {
            [
                ("sqrt(8) + 2", "2 + 2√2 · 20 kesin basamak", "Tam + Ondalık"),
                (
                    "diff(x^3 * sin(x), x)",
                    "Adım adım sembolik türev",
                    "Analiz",
                ),
                (
                    "r = 1 + cos(theta)",
                    "Kutupsal kardioid · eğim dy/dx",
                    "Kutupsal 2D",
                ),
                (
                    "2^(2^30)",
                    "323 milyon basamak · sıfır bellek taşması",
                    "Boyut Koruması",
                ),
            ]
        } else {
            [
                (
                    "sqrt(8) + 2",
                    "2 + 2√2 · 20 guaranteed digits",
                    "Exact + Dec",
                ),
                (
                    "diff(x^3 * sin(x), x)",
                    "Step-by-step symbolic derivative",
                    "Calculus",
                ),
                (
                    "r = 1 + cos(theta)",
                    "Polar cardioid · tangent slope dy/dx",
                    "Polar 2D",
                ),
                (
                    "2^(2^30)",
                    "323 million digits · zero OOM guard",
                    "Size Guard",
                ),
            ]
        };

        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .w_full()
            .py(px(48.0))
            .px(px(24.0))
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(26.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(to_gpui(c.text))
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(580.0))
                    .text_size(px(14.0))
                    .text_color(to_gpui(c.muted))
                    .child(subtitle),
            )
            .child(
                div()
                    .mt(px(18.0))
                    .w_full()
                    .max_w(px(740.0))
                    .flex()
                    .flex_wrap()
                    .gap(px(12.0))
                    .children(
                        starters
                            .into_iter()
                            .enumerate()
                            .map(|(idx, (expr, desc, tag))| {
                                let expr_owned = expr.to_owned();
                                div()
                                    .id(("starter-card", idx))
                                    .cursor_pointer()
                                    .w(px(356.0))
                                    .p(px(16.0))
                                    .rounded(px(theme.radii.card))
                                    .bg(to_gpui(c.card))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.submit_expression(&expr_owned, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(15.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(to_gpui(theme.math.exact))
                                                    .child(expr),
                                            )
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(to_gpui(theme.math.exact_badge))
                                                    .text_size(px(11.0))
                                                    .text_color(to_gpui(theme.math.exact))
                                                    .child(tag),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(to_gpui(c.muted))
                                            .child(desc),
                                    )
                            }),
                    ),
            )
    }

    fn render_cell(
        &self,
        cell: &WorksheetCell,
        theme: &Theme,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Div {
        let c = theme.colors;
        let m = theme.math;
        let cell_id = cell.id;
        let show_steps_label = self
            .locale
            .get("cell.show_steps", "Show step-by-step")
            .to_owned();
        let hide_steps_label = self.locale.get("cell.hide_steps", "Hide steps").to_owned();
        let exact_badge_label = self
            .locale
            .get("cell.exact_badge", "= Exact Result")
            .to_owned();
        let stale_label = self.locale.get("cell.stale_badge", "Outdated").to_owned();
        let cancel_label = self.locale.get("cell.cancel", "Cancel").to_owned();
        let cancelled_msg = self
            .locale
            .get(
                "cell.cancelled",
                "Calculation cancelled — worksheet untouched.",
            )
            .to_owned();
        let more_label = self.locale.get("chips.more", "More").to_owned();
        let deg_warn_text = self
            .locale
            .get(
                "warnings.degree_calculus",
                "Degree mode active: calculus operations include the π/180 chain factor.",
            )
            .to_owned();
        let switch_rad_label = self
            .locale
            .get("warnings.switch_to_rad", "Switch to Radians")
            .to_owned();

        let visible_chips: Vec<(ChipSpec, String)> = cell
            .classification
            .visible_chips()
            .map(|ch| (ch.clone(), self.format_chip_label(ch)))
            .collect();
        let overflow_chips: Vec<(ChipSpec, String)> = if cell.overflow_open {
            cell.classification
                .overflow
                .iter()
                .map(|ch| (ch.clone(), self.format_chip_label(ch)))
                .collect()
        } else {
            Vec::new()
        };
        let has_overflow = cell.classification.has_overflow();

        let is_running_progress = matches!(
            cell.status,
            CellStatus::Running {
                show_progress: true,
                ..
            }
        );
        let is_cancelled = matches!(cell.status, CellStatus::Cancelled);

        div()
            .w_full()
            .max_w(px(820.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            // Preserved immutable input card + K10 smart chips
            .child(
                div()
                    .w_full()
                    .p(px(16.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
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
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(to_gpui(c.muted))
                                            .child(format!("#{cell_id}")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(17.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(to_gpui(c.text))
                                            .child(cell.input_raw.clone()),
                                    ),
                            )
                            .when(cell.stale, |row| {
                                row.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(to_gpui(c.bg))
                                        .text_size(px(11.0))
                                        .text_color(to_gpui(c.secondary_text))
                                        .child(stale_label),
                                )
                            }),
                    )
                    // Contextual smart chips: 1 primary + <=3 secondary + More
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .children(visible_chips.into_iter().enumerate().map(
                                |(idx, (chip, label))| {
                                    let action = chip.action.clone();
                                    let (bg, fg, border) = if chip.is_primary {
                                        (c.chip_primary_bg, c.chip_primary_text, c.chip_primary_bg)
                                    } else {
                                        (c.chip_bg, c.chip_text, c.chip_border)
                                    };
                                    div()
                                        .id((SharedString::from(format!("chip-{cell_id}")), idx))
                                        .cursor_pointer()
                                        .px(px(11.0))
                                        .py(px(4.0))
                                        .rounded_full()
                                        .bg(to_gpui(bg))
                                        .border_1()
                                        .border_color(to_gpui(border))
                                        .text_size(px(12.0))
                                        .font_weight(if chip.is_primary {
                                            gpui::FontWeight::MEDIUM
                                        } else {
                                            gpui::FontWeight::NORMAL
                                        })
                                        .text_color(to_gpui(fg))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.dispatch_cell_action(cell_id, &action, cx);
                                        }))
                                        .child(label)
                                },
                            ))
                            .when(has_overflow, |row| {
                                row.child(
                                    div()
                                        .id(SharedString::from(format!("more-{cell_id}")))
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded_full()
                                        .bg(to_gpui(c.bg))
                                        .text_size(px(12.0))
                                        .text_color(to_gpui(c.muted))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(target) =
                                                this.cells.iter_mut().find(|x| x.id == cell_id)
                                            {
                                                target.overflow_open = !target.overflow_open;
                                                cx.notify();
                                            }
                                        }))
                                        .child(format!("⋯ {more_label}")),
                                )
                            })
                            .children(overflow_chips.into_iter().enumerate().map(
                                |(idx, (chip, label))| {
                                    let action = chip.action.clone();
                                    div()
                                        .id((
                                            SharedString::from(format!("ovchip-{cell_id}")),
                                            idx,
                                        ))
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded_full()
                                        .bg(to_gpui(c.chip_bg))
                                        .border_1()
                                        .border_color(to_gpui(c.chip_border))
                                        .text_size(px(12.0))
                                        .text_color(to_gpui(c.chip_text))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.dispatch_cell_action(cell_id, &action, cx);
                                        }))
                                        .child(label)
                                },
                            )),
                    ),
            )
            // 150 ms delayed progress strip + real Cancel button
            .when(is_running_progress, |col| {
                col.child(
                    div()
                        .w_full()
                        .px(px(14.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .bg(to_gpui(c.card))
                        .border_1()
                        .border_color(to_gpui(c.border))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(to_gpui(c.muted))
                                .child("Computing in isolated worker…"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("cancel-{cell_id}")))
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .bg(to_gpui(c.bg))
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(to_gpui(c.secondary_text))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_or_close(window, cx);
                                }))
                                .child(format!("{cancel_label} (Esc)")),
                        ),
                )
            })
            // Cancelled banner (input preserved untouched!)
            .when(is_cancelled, |col| {
                col.child(
                    div()
                        .px(px(14.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .bg(to_gpui(c.step_bg))
                        .text_size(px(12.0))
                        .text_color(to_gpui(c.muted))
                        .child(cancelled_msg),
                )
            })
            // Attached Solution Cards with 3 px primary left stripe
            .children(cell.solutions.iter().enumerate().map(|(sol_idx, sol)| {
                let exact_badge = exact_badge_label.clone();
                let show_steps = show_steps_label.clone();
                let hide_steps = hide_steps_label.clone();
                let deg_warn = deg_warn_text.clone();
                let switch_rad = switch_rad_label.clone();

                match &sol.result {
                    Ok(dto) => {
                        let shown_exact = if dto.exact_unicode.is_empty() {
                            dto.exact_code.clone()
                        } else {
                            dto.exact_unicode.clone()
                        };
                        let show_exact_line = self.output_format != OutputFormat::DecimalOnly
                            || dto.decimal_guaranteed.is_none();
                        let show_dec_line = self.output_format != OutputFormat::ExactOnly;
                        let step_count = dto.steps.len();
                        let steps_expanded = sol.steps_expanded;
                        let steps_clone = dto.steps.clone();
                        let deg_hint = dto.degree_calculus_hint;
                        let size_est = dto.size_estimate.clone();
                        let dec_val = dto.decimal_guaranteed.clone();

                        div()
                            .w_full()
                            .p(px(16.0))
                            .rounded(px(theme.radii.card))
                            .bg(to_gpui(c.card))
                            .border_1()
                            .border_color(to_gpui(c.border))
                            .border_l(px(3.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            // Header pill: action + Exact Result badge
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(to_gpui(m.exact_badge))
                                                    .text_size(px(11.0))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(to_gpui(m.exact))
                                                    .child(exact_badge),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(to_gpui(c.muted))
                                                    .child(sol.action_label.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(to_gpui(c.muted))
                                            .child(format!("{:.1} ms", dto.meta.timing_ms)),
                                    ),
                            )
                            // Primary Exact Unicode Result (24 px — largest thing on screen!)
                            .when(show_exact_line, |card| {
                                card.child(
                                    div()
                                        .text_size(px(24.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(to_gpui(m.exact))
                                        .child(shown_exact),
                                )
                            })
                            // Guaranteed Decimal Approximation
                            .when_some(
                                if show_dec_line { dec_val } else { None },
                                |card, dec| {
                                    card.child(
                                        div()
                                            .text_size(px(15.0))
                                            .text_color(to_gpui(m.approx))
                                            .child(format!("≈ {dec}")),
                                    )
                                },
                            )
                            // Unmaterialized Huge Power SizeEstimate Card (e.g. 2^(2^30))
                            .when_some(size_est, |card, est| {
                                card.child(
                                    div()
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .rounded(px(8.0))
                                        .bg(to_gpui(c.step_bg))
                                        .text_size(px(13.0))
                                        .text_color(to_gpui(m.approx))
                                        .child(format!(
                                            "{} digits · {}… × 10^{}",
                                            format_grouped_u64(est.digits),
                                            est.leading,
                                            est.exp10
                                        )),
                                )
                            })
                            // Calm one-line Degree-mode calculus warning + Switch to Radians chip
                            .when(deg_hint, |card| {
                                card.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(to_gpui(c.step_bg))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(to_gpui(c.secondary_text))
                                                .child(deg_warn),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "rad-hint-{cell_id}-{sol_idx}"
                                                )))
                                                .cursor_pointer()
                                                .px(px(10.0))
                                                .py(px(3.0))
                                                .rounded_full()
                                                .bg(to_gpui(c.chip_primary_bg))
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(to_gpui(c.chip_primary_text))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.switch_to_radians_and_rerun(cell_id, cx);
                                                }))
                                                .child(switch_rad),
                                        ),
                                )
                            })
                            // Expandable Step-by-Step Pedagogical Drawer (EN / TR)
                            .when(step_count > 0, |card| {
                                card.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "steps-btn-{cell_id}-{sol_idx}"
                                        )))
                                        .cursor_pointer()
                                        .text_size(px(12.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(to_gpui(c.primary))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(target) =
                                                this.cells.iter_mut().find(|x| x.id == cell_id)
                                                && let Some(s) = target.solutions.get_mut(sol_idx)
                                            {
                                                s.steps_expanded = !s.steps_expanded;
                                                cx.notify();
                                            }
                                        }))
                                        .child(if steps_expanded {
                                            format!("{hide_steps} ▴")
                                        } else {
                                            format!("{show_steps} ({step_count}) ▾")
                                        }),
                                )
                            })
                            .when(steps_expanded && !steps_clone.is_empty(), |card| {
                                card.child(
                                    div()
                                        .w_full()
                                        .p(px(12.0))
                                        .rounded(px(10.0))
                                        .bg(to_gpui(c.step_bg))
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.0))
                                        .children(steps_clone.into_iter().enumerate().map(
                                            |(i, st)| {
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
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
                                                            .text_size(px(11.0))
                                                            .text_color(to_gpui(c.muted))
                                                            .child(st.why),
                                                    )
                                            },
                                        )),
                                )
                            })
                    }
                    Err(err) => div()
                        .w_full()
                        .p(px(14.0))
                        .rounded(px(theme.radii.card))
                        .bg(to_gpui(c.card))
                        .border_1()
                        .border_color(to_gpui(c.border))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(to_gpui(m.error))
                                .child(format!("{} · {:?}", sol.action_label, err.kind)),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(to_gpui(c.text))
                                .child(err.message.clone()),
                        ),
                }
            }))
    }

    fn render_bottom_bar(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let dec_label = self.decimal_setting.short_label(self.lang);
        let run_label = self.locale.get("chips.evaluate", "Evaluate").to_owned();

        div()
            .w_full()
            .px(px(20.0))
            .py(px(12.0))
            .bg(to_gpui(c.sidebar))
            .border_t_1()
            .border_color(to_gpui(c.border))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(820.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_1().child(self.input.clone()))
                    .child(
                        div()
                            .id("btn-decimal-sep")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(9.0))
                            .rounded(px(10.0))
                            .bg(to_gpui(c.card))
                            .border_1()
                            .border_color(to_gpui(c.border))
                            .text_size(px(12.0))
                            .text_color(to_gpui(c.muted))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.decimal_setting = this.decimal_setting.next();
                                cx.notify();
                            }))
                            .child(dec_label),
                    )
                    .child(
                        div()
                            .id("btn-run-expr")
                            .cursor_pointer()
                            .px(px(16.0))
                            .py(px(9.0))
                            .rounded(px(10.0))
                            .bg(to_gpui(c.chip_primary_bg))
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(to_gpui(c.chip_primary_text))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let text = this.input.read(cx).text().to_owned();
                                this.submit_expression(&text, window, cx);
                            }))
                            .child(run_label),
                    ),
            )
    }

    fn render_command_palette(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let items = self.filtered_palette_items();

        div()
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
            .flex()
            .justify_center()
            .pt(px(72.0))
            .child(
                div()
                    .w(px(560.0))
                    .max_h(px(460.0))
                    .p(px(14.0))
                    .rounded(px(theme.radii.panel))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(self.palette_input.clone())
                    .child(
                        div()
                            .id("palette-list")
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .children(items.into_iter().enumerate().map(|(idx, item)| {
                                let cmd = item.cmd;
                                div()
                                    .id(("palette-item", idx))
                                    .cursor_pointer()
                                    .px(px(12.0))
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(to_gpui(c.step_bg))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.execute_palette_cmd(cmd.clone(), window, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(to_gpui(c.text))
                                            .child(item.title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(to_gpui(c.muted))
                                            .child(item.hint),
                                    )
                            })),
                    ),
            )
    }
}

impl Render for MathrixWorkspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = cx.global::<AppTheme>().theme.clone();
        let c = theme.colors;
        let is_empty = self.cells.is_empty();
        let cell_views: Vec<_> = self
            .cells
            .iter()
            .map(|cell| self.render_cell(cell, &theme, cx))
            .collect();

        div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .bg(to_gpui(c.canvas))
            .text_color(to_gpui(c.text))
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_open_palette))
            .on_action(cx.listener(Self::on_cancel_action))
            .child(self.render_top_bar(&theme, cx))
            .child(
                div()
                    .id("worksheet-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .px(px(24.0))
                    .py(px(20.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.0))
                    .when(is_empty, |area| area.child(self.render_welcome(&theme, cx)))
                    .children(cell_views),
            )
            .child(self.render_bottom_bar(&theme, cx))
            .when(self.palette_open, |root| {
                root.child(self.render_command_palette(&theme, cx))
            })
    }
}

#[derive(Clone, Debug)]
struct PaletteItem {
    title: String,
    hint: String,
    cmd: PaletteCmd,
}

#[derive(Clone, Debug)]
enum PaletteCmd {
    RunExpr(String),
    ToggleAngle,
    ToggleDomain,
    SetTheme(ThemeSpec),
}

fn top_pill(
    id: &'static str,
    label: String,
    c: &mathrix_theme::ThemeColors,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .cursor_pointer()
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .bg(to_gpui(c.card))
        .border_1()
        .border_color(to_gpui(c.border))
        .text_size(px(12.0))
        .text_color(to_gpui(c.text))
        .child(label)
}

fn make_input_palette(theme: &Theme) -> InputPalette {
    let c = theme.colors;
    InputPalette {
        bg: to_gpui(c.input_well),
        border: to_gpui(c.border),
        border_focused: to_gpui(c.primary),
        text: to_gpui(c.text),
        placeholder: to_gpui(theme.math.placeholder),
        caret: to_gpui(c.primary),
        selection: to_gpui(c.primary.with_alpha(0.24)),
    }
}

fn choose_default_runnable_action(classification: &Classification) -> ChipAction {
    if let Some(primary) = &classification.primary {
        match &primary.action {
            ChipAction::Evaluate
            | ChipAction::Simplify
            | ChipAction::Expand
            | ChipAction::Decimal
            | ChipAction::Differentiate { .. }
            | ChipAction::PolarSlope { .. } => return primary.action.clone(),
            ChipAction::PlotPolar2D { var } => {
                // Polar curve starter: immediately compute exact polar tangent slope `dy/dx`
                // while Plot2D/Polar2D drawer arrives in Sprint 3!
                return ChipAction::PolarSlope { var: var.clone() };
            }
            _ => {}
        }
    }
    ChipAction::Evaluate
}

fn build_request_body(
    canonical: &str,
    action: &ChipAction,
    opts: EvalOpts,
) -> Result<RequestBody, String> {
    match action {
        ChipAction::Evaluate | ChipAction::Simplify | ChipAction::Expand | ChipAction::Decimal => {
            Ok(RequestBody::Eval {
                input: canonical.to_owned(),
                opts,
            })
        }
        ChipAction::Differentiate { var } => Ok(RequestBody::Diff {
            input: canonical.to_owned(),
            var: var.clone(),
            opts,
        }),
        ChipAction::PolarSlope { var } => {
            // If input is `r = f(theta)`, extract the RHS `f(theta)` cleanly.
            let rhs = extract_polar_rhs(canonical).unwrap_or_else(|| canonical.to_owned());
            Ok(RequestBody::Eval {
                input: format!("polar_slope({rhs}, {var})"),
                opts,
            })
        }
        ChipAction::Plot2D { .. } | ChipAction::PlotPolar2D { .. } => Err(
            "Interactive 2D / Polar2D plotting drawer lands in Sprint 3 (`mathrix-plot`)."
                .to_owned(),
        ),
        ChipAction::Solve { .. } => {
            Err("Symbolic equation solver (`mathrix-solve`) lands in Sprint 3.".to_owned())
        }
        ChipAction::IsPrime | ChipAction::PrimeFactors | ChipAction::Divisors => {
            Err("Number theory operations (`mathrix-ops-nt`) land in v0.2.".to_owned())
        }
        _ => Err("This operation is scheduled for an upcoming sprint.".to_owned()),
    }
}

fn extract_polar_rhs(canonical: &str) -> Option<String> {
    let parsed = parse(canonical, &ParseConfig::default());
    let (rhs_id, _) = detect_polar_curve(&parsed.ast)?;
    let span = parsed.ast.get(rhs_id).span;
    canonical
        .get(span.start as usize..span.end as usize)
        .map(|s| s.trim().to_owned())
}

/// Converts linear comma-decimal input (`1,5` + `;` arg separator) into canonical dot-decimal
/// MathRix syntax for the isolated worker (ADR-0008).
fn normalize_input_to_dot(input: &str, mark: DecimalMark) -> String {
    if mark == DecimalMark::Dot {
        return input.to_owned();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    for (i, ch) in input.char_indices() {
        match ch {
            ';' => out.push(','),
            ',' => {
                let prev_digit = i > 0 && bytes[i - 1].is_ascii_digit();
                let next_digit = i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
                if prev_digit && next_digit {
                    out.push('.');
                } else {
                    out.push(',');
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn format_grouped_u64(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().enumerate() {
        if idx > 0 && (s.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

// Keep unused imports clean for helper checks on AngleMode / DomainMode.
const _: (AngleMode, DomainMode) = (AngleMode::Degree, DomainMode::Real);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_cycles_all_six_palettes_and_returns_to_default() {
        let mut app_theme = AppTheme::default_theme();
        let start = app_theme.theme.spec();
        let mut visited = vec![start];
        for _ in 0..6 {
            app_theme.cycle_next();
            visited.push(app_theme.theme.spec());
        }
        assert_eq!(visited[0], visited[6]);
        let unique: std::collections::HashSet<_> = visited[..6].iter().copied().collect();
        assert_eq!(unique.len(), 6);
    }

    #[test]
    fn decimal_separator_normalization_handles_comma_mode_and_semicolon_args() {
        assert_eq!(
            DecimalSetting::Auto.resolved_mark(LangDto::En),
            DecimalMark::Dot
        );
        assert_eq!(
            DecimalSetting::Auto.resolved_mark(LangDto::Tr),
            DecimalMark::Comma
        );
        assert_eq!(
            DecimalSetting::Dot.resolved_mark(LangDto::Tr),
            DecimalMark::Dot
        );
        assert_eq!(
            DecimalSetting::Comma.resolved_mark(LangDto::En),
            DecimalMark::Comma
        );

        assert_eq!(
            normalize_input_to_dot("1,5 + max(2,5; 3,75)", DecimalMark::Comma),
            "1.5 + max(2.5, 3.75)"
        );
        assert_eq!(
            normalize_input_to_dot("diff(x^2, x)", DecimalMark::Comma),
            "diff(x^2, x)"
        );
        assert_eq!(
            normalize_input_to_dot("1.5 + 2.5", DecimalMark::Dot),
            "1.5 + 2.5"
        );
    }

    #[test]
    fn grouped_digits_and_polar_rhs_extraction_work_cleanly() {
        assert_eq!(format_grouped_u64(0), "0");
        assert_eq!(format_grouped_u64(999), "999");
        assert_eq!(format_grouped_u64(1_000), "1,000");
        assert_eq!(format_grouped_u64(323_228_497), "323,228,497");

        assert_eq!(
            extract_polar_rhs("r = 1 + cos(theta)").as_deref(),
            Some("1 + cos(theta)")
        );
        assert!(extract_polar_rhs("y = x^2 + 1").is_none());
    }

    #[test]
    fn turkish_folding_covers_all_turkish_letters() {
        assert_eq!(fold_turkish_search("İIıiĞğŞşÇçÖöÜü"), "iiiiggssccoouu");
        let tr = UiLocale::load(LangDto::Tr);
        let en = UiLocale::load(LangDto::En);
        assert_ne!(
            tr.get("topbar.angle_deg", ""),
            en.get("topbar.angle_deg", "")
        );
    }
}
