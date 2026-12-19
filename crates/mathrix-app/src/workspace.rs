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

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, Corners, Entity, FocusHandle, Focusable,
    Image, ImageFormat, KeyBinding, MouseButton, PaintQuad, Pixels, ScrollHandle, SharedString,
    Subscription, Window, actions, canvas, div, fill, img, point, prelude::*, px, size,
};
use mathrix_classify::{
    ChipAction, ChipSpec, Classification, InputKind, classify, detect_polar_curve,
};
use mathrix_editor::{
    MathViewCache, paint_math_box_interactive, render_math_box, surface_ast_to_dnode,
};
use mathrix_export::{ExportFormat, export_expression, export_worksheet};
use mathrix_ir::{AngleMode, DomainMode};
use mathrix_mathlayout::{
    ColorRole, LayoutItem, MathMetrics, attach_source_spans, layout_dnode_with_role,
};
use mathrix_mcp::{LiveGateConfig, LiveServer, default_live_endpoint, generate_session_token};
use mathrix_plot::{PlotLabels, PlotSeriesSpec, PlotView, PlotViewEvent, RootMarker};
use mathrix_proto::{
    AngleDto, CellCacheDto, CellKindDto, DecimalDisplayDto, DomainDto, ErrorDto, ErrorKind,
    EvalOpts, GoalDto, LIVE_PROTOCOL_VERSION, LangDto, LiveAction, LiveCellSummary, LiveResponse,
    LiveScope, PlotConfigDto, RequestBody, ResultDto, SceneKind, SolutionSetKindDto, StepLevelDto,
    WorksheetCellDto, WorksheetDoc, WorksheetSettingsDto, current_build_id, hash_cell_input,
};
use mathrix_syntax::{DecimalMark, ParseConfig, parse};
use mathrix_theme::{GridKind, Theme, ThemeId, ThemeMode, ThemeSpec};

use crate::courses::{CourseExampleAction, CourseStatus, Department, filter_courses};
use crate::i18n::{UiLocale, fold_turkish_search};
use crate::icons::{UiIcon, ui_icon};
use crate::input::{ExprInput, InputEvent, InputPalette, SLOT_PLACEHOLDER, map_visual_slots};
use crate::persistence::{default_worksheet_path, load_worksheet, save_worksheet_atomic};
use crate::prefs::{AppPrefs, PrefDecimalMark, PrefPage, load_default_prefs, save_default_prefs};
use crate::proofs_ui::{ProofsState, ProofsTab};
use crate::reference::{
    InteractiveTarget, KeypadFace, KeypadTab, KeypadWidth, MathReferenceEntry, RefCategory,
    search_math_reference, search_math_reference_by_category,
};
use crate::solvers_ui::{MatrixOp, SolverTool, SolversState};
use crate::theme_adapter::{
    AppTheme, CODE_FONT_FAMILY, MATH_FONT_FAMILY, UI_FONT_FAMILY, card_shadow, to_gpui,
};
use crate::worker_bridge::WorkerBridge;

actions!(
    mathrix_workspace,
    [
        OpenCommandPalette,
        OpenCourses,
        CancelActiveJob,
        SaveWorksheet,
        OpenWorksheet
    ]
);

/// Registers workspace-level shortcuts (`Ctrl+K`, `Ctrl+D`, `Ctrl+S`, `Ctrl+O`, `Esc`).
pub(crate) fn bind_workspace_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-k", OpenCommandPalette, None),
        KeyBinding::new("cmd-k", OpenCommandPalette, None),
        KeyBinding::new("ctrl-d", OpenCourses, None),
        KeyBinding::new("cmd-d", OpenCourses, None),
        KeyBinding::new("ctrl-s", SaveWorksheet, None),
        KeyBinding::new("cmd-s", SaveWorksheet, None),
        KeyBinding::new("ctrl-o", OpenWorksheet, None),
        KeyBinding::new("cmd-o", OpenWorksheet, None),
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

    fn localized_label(self, locale: &UiLocale, lang: LangDto) -> String {
        match self {
            Self::Auto => {
                let mark = match lang {
                    LangDto::Tr => ",",
                    LangDto::En => ".",
                };
                let auto = locale.get("settings.decimal_auto", "Auto");
                let short = auto.split('(').next().unwrap_or(auto).trim();
                format!("{short} ({mark})")
            }
            Self::Dot => locale.get("settings.decimal_dot", "Dot (.)").to_owned(),
            Self::Comma => locale.get("settings.decimal_comma", "Comma (,)").to_owned(),
        }
    }
}

/// Hard cap on queued incoming Live AI IPC actions between 50 ms UI drain ticks.
const MAX_LIVE_QUEUE: usize = 64;

/// Embedded 128×128 Porcelain Prism M-Saddle + Coral Dot app icon (`assets/icons/mathrix-icon-128.png`).
const BRAND_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/mathrix-icon-128.png");

#[derive(Clone, Debug)]
struct SolutionEntry {
    action_label: String,
    result: Result<ResultDto, ErrorDto>,
    steps_expanded: bool,
    from_cache: bool,
    domain: DomainDto,
    angle: AngleDto,
}

#[derive(Clone, Debug)]
enum IncomingLiveEvent {
    AppendCell {
        stable_id: String,
        input_code: String,
    },
    RenderPlotScene {
        config: PlotConfigDto,
    },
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

/// Top-level studio navigation pages (`Worksheet | Graphing | Solvers | Proofs`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppPage {
    #[default]
    Worksheet,
    Graphing,
    Solvers,
    Proofs,
}

/// Hidden live DX11 screenshot QA scene selector (`--qa-view <name>`).
/// Normal arg-free launches never construct or apply a [`QaView`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum QaView {
    Welcome,
    Worksheet,
    Keypad,
    CtrlK,
    CtrlD,
    Graphing2d,
    Graphing3d,
    GraphingField,
    GraphingComplex,
    SolversTriangle,
    SolversMatrix,
    ProofsTopology,
    ProofsVerdict,
}

impl QaView {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "welcome" => Some(Self::Welcome),
            "worksheet" => Some(Self::Worksheet),
            "keypad" => Some(Self::Keypad),
            "ctrl_k" | "ctrl-k" | "palette" => Some(Self::CtrlK),
            "ctrl_d" | "ctrl-d" | "courses" => Some(Self::CtrlD),
            "graphing_2d" | "graphing-2d" | "2d" => Some(Self::Graphing2d),
            "graphing_3d" | "graphing-3d" | "3d" => Some(Self::Graphing3d),
            "graphing_field" | "graphing-field" | "field" => Some(Self::GraphingField),
            "graphing_complex" | "graphing-complex" | "complex" => Some(Self::GraphingComplex),
            "solvers_triangle" | "solvers-triangle" | "triangle" => Some(Self::SolversTriangle),
            "solvers_matrix" | "solvers-matrix" | "matrix" => Some(Self::SolversMatrix),
            "proofs_topology" | "proofs-topology" | "topology" => Some(Self::ProofsTopology),
            "proofs_verdict" | "proofs-verdict" | "verdict" => Some(Self::ProofsVerdict),
            _ => None,
        }
    }
}

/// Interactive visualization mode inside the `Graphing` studio (`2D | 3D | Field | Complex`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum GraphMode {
    #[default]
    Plot2D,
    Plot3D,
    Field,
    Complex,
}

impl GraphMode {
    const ALL: [Self; 4] = [Self::Plot2D, Self::Plot3D, Self::Field, Self::Complex];

    const fn label(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Plot2D, _) => "2D",
            (Self::Plot3D, _) => "3D",
            (Self::Field, false) => "Field",
            (Self::Field, true) => "Alan",
            (Self::Complex, false) => "Complex",
            (Self::Complex, true) => "Kompleks",
        }
    }

    fn sidebar_title(self, curve_count: usize, is_tr: bool) -> String {
        match (self, is_tr) {
            (Self::Plot2D, true) => format!("Eğriler ({curve_count})"),
            (Self::Plot2D, false) => format!("Curves ({curve_count})"),
            (Self::Plot3D, true) => "3B Yüzey & Eğriler".to_owned(),
            (Self::Plot3D, false) => "3D Surfaces & Curves".to_owned(),
            (Self::Field, true) => "Alanlar, LP & Modüler EC".to_owned(),
            (Self::Field, false) => "Fields, LP & Modular EC".to_owned(),
            (Self::Complex, true) => "Kompleks Düzlem".to_owned(),
            (Self::Complex, false) => "Complex Plane".to_owned(),
        }
    }

    const fn input_placeholder(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Plot2D, true) => "sin(x) veya r = 1+cos(θ)",
            (Self::Plot2D, false) => "sin(x) or r = 1+cos(θ)",
            (Self::Plot3D, _) => "x^2 - y^2",
            (Self::Field, _) => "[y, -sin(x)]",
            (Self::Complex, _) => "(z^2 - 1)/(z^2 + 1)",
        }
    }

    const fn add_button_label(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Plot2D, true) => "+ Ekle",
            (Self::Plot2D, false) => "+ Add",
            (_, true) => "Çiz",
            (_, false) => "Plot",
        }
    }
}

/// Pure, testable state model for the multi-curve `Graphing` studio sidebar & canvas.
#[derive(Clone, Debug, Default)]
struct GraphStudioState {
    curves: Vec<PlotSeriesSpec>,
    next_id: u64,
}

impl GraphStudioState {
    fn new() -> Self {
        Self {
            curves: Vec::new(),
            next_id: 1,
        }
    }

    fn add_or_activate(
        &mut self,
        expr: &str,
        kind: SceneKind,
        exact_roots: Vec<RootMarker>,
    ) -> u64 {
        let trimmed = expr.trim();
        if let Some(existing) = self
            .curves
            .iter_mut()
            .find(|c| c.expr == trimmed && c.kind == kind)
        {
            existing.visible = true;
            if !exact_roots.is_empty() {
                existing.exact_roots = exact_roots;
            }
            return existing.id;
        }
        let id = self.next_id;
        self.next_id += 1;
        let color_index = (id.saturating_sub(1) as usize) % 6;
        self.curves.push(PlotSeriesSpec {
            id,
            expr: trimmed.to_owned(),
            kind,
            visible: true,
            color_index,
            exact_roots,
        });
        id
    }

    fn toggle_visible(&mut self, id: u64) {
        if let Some(c) = self.curves.iter_mut().find(|c| c.id == id) {
            c.visible = !c.visible;
        }
    }

    fn remove(&mut self, id: u64) {
        self.curves.retain(|c| c.id != id);
    }
}

#[derive(Clone, Debug)]
struct FullscreenPlotOverlay {
    title: String,
    kind: SceneKind,
    view: Entity<PlotView>,
}

#[derive(Clone, Debug)]
struct WorksheetCell {
    id: u64,
    stable_id: String,
    kind: CellKindDto,
    input_raw: String,
    input_canonical: String,
    note_markdown: Option<String>,
    classification: Classification,
    solutions: Vec<SolutionEntry>,
    status: CellStatus,
    stale: bool,
    overflow_open: bool,
    last_action: Option<ChipAction>,
    ai_authored: bool,
    plot_config: Option<PlotConfigDto>,
    inline_plot: Option<Entity<PlotView>>,
    extra: BTreeMap<String, serde_json::Value>,
}

/// Root GPUI view for the MathRix desktop window.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct MathrixWorkspace {
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    brand_icon: Arc<Image>,
    pub(crate) math_cache: RefCell<MathViewCache>,
    pub(crate) active_page: AppPage,
    input: Entity<ExprInput>,
    palette_input: Entity<ExprInput>,
    graph_input: Entity<ExprInput>,
    graph_plot_view: Entity<PlotView>,
    graph_studio: GraphStudioState,
    graph_mode: GraphMode,
    fullscreen_plot: Option<FullscreenPlotOverlay>,
    pub(crate) solvers: SolversState,
    pub(crate) proofs: ProofsState,
    _subscriptions: Vec<Subscription>,
    pub(crate) bridge: WorkerBridge,
    cells: Vec<WorksheetCell>,
    next_cell_id: u64,
    // Desktop UI defaults per ADR-0008: Real + Degree + Dual output.
    pub(crate) domain: DomainDto,
    pub(crate) angle: AngleDto,
    output_format: OutputFormat,
    decimal_setting: DecimalSetting,
    pub(crate) lang: LangDto,
    locale: UiLocale,
    palette_open: bool,
    palette_query: String,
    palette_category: RefCategory,
    palette_selected_ref_id: Option<&'static str>,
    courses_open: bool,
    courses_input: Entity<ExprInput>,
    courses_query: String,
    courses_dept: Option<Department>,
    prefs: AppPrefs,
    keypad_open: bool,
    keypad_tab: KeypadTab,
    // `.mathrix` persistence state & lossless round-trip metadata (ADR-0013)
    current_file: Option<PathBuf>,
    read_only_doc: bool,
    doc_title: String,
    doc_definitions: Vec<(String, String)>,
    doc_assumptions: Vec<String>,
    pub(crate) doc_digits: u32,
    doc_extra: BTreeMap<String, serde_json::Value>,
    settings_extra: BTreeMap<String, serde_json::Value>,
    status_banner: Option<String>,
    // Opt-in Live AI IPC state (OFF by default!)
    live_server: Option<LiveServer>,
    live_active: bool,
    live_scope_read: bool,
    live_scope_append: bool,
    live_scope_plot: bool,
    live_token: String,
    live_endpoint: String,
    live_queue: Arc<Mutex<Vec<IncomingLiveEvent>>>,
    live_cells_snapshot: Arc<Mutex<Vec<LiveCellSummary>>>,
    live_ai_seq: Arc<AtomicU64>,
    live_poll_gen: Arc<AtomicBool>,
}

impl Focusable for MathrixWorkspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MathrixWorkspace {
    /// Constructs a new empty MathRix workspace focused on the bottom expression input.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let prefs = load_default_prefs();
        cx.update_global::<AppTheme, _>(|t, _| t.set_spec(prefs.theme_spec()));
        let lang = prefs.lang;
        let angle = prefs.angle;
        let domain = prefs.domain;
        let decimal_setting = match prefs.decimal_mark {
            PrefDecimalMark::Auto => DecimalSetting::Auto,
            PrefDecimalMark::Dot => DecimalSetting::Dot,
            PrefDecimalMark::Comma => DecimalSetting::Comma,
        };
        let active_page = match prefs.active_page {
            PrefPage::Worksheet => AppPage::Worksheet,
            PrefPage::Graphing => AppPage::Graphing,
            PrefPage::Solvers => AppPage::Solvers,
            PrefPage::Proofs => AppPage::Proofs,
        };
        let locale = UiLocale::load(lang);
        let theme = cx.global::<AppTheme>().theme.clone();
        let input_palette = make_input_palette(&theme);

        let placeholder = locale
            .get(
                "cell.input_placeholder",
                "Type math, e.g. sqrt(8)+2 or sin(x)...",
            )
            .to_owned();
        let init_decimal_mark = decimal_setting.resolved_mark(lang);
        let init_input_theme = theme.clone();
        let input = cx.new(|cx| {
            let mut inp = ExprInput::new(placeholder, input_palette, cx);
            inp.set_math_2d_mode(false, cx);
            inp.set_borderless(true, cx);
            inp.set_text_size(15.0, cx);
            inp.set_math_context(init_input_theme, init_decimal_mark, cx);
            inp
        });

        let palette_placeholder = locale
            .get(
                "topbar.command_palette",
                "Command Palette — type an expression, theme, or action...",
            )
            .to_owned();
        let palette_input = cx.new(|cx| ExprInput::new(palette_placeholder, input_palette, cx));
        let courses_placeholder = if lang == LangDto::Tr {
            "34 derste ara: sayılar, analiz, integral, kriptografi, geometri…"
        } else {
            "Search 34 courses: number theory, analysis, integral, cryptography…"
        };
        let courses_input = cx.new(|cx| ExprInput::new(courses_placeholder, input_palette, cx));
        let graph_input = cx.new(|cx| {
            let mut inp = ExprInput::new(
                GraphMode::Plot2D.input_placeholder(lang == LangDto::Tr),
                input_palette,
                cx,
            );
            inp.set_text_size(12.5, cx);
            inp
        });

        let plot_theme = theme.clone();
        let init_plot_labels = build_plot_labels(&locale);
        let plot_angle = match angle {
            AngleDto::Deg => AngleMode::Degree,
            AngleDto::Rad => AngleMode::Radian,
        };
        let graph_plot_view = cx.new(|cx| {
            let mut pv = PlotView::new(plot_theme);
            pv.set_show_header(false, cx);
            pv.set_angle_mode(plot_angle, cx);
            pv.set_labels(init_plot_labels, cx);
            pv.set_series(&[], cx);
            pv
        });

        let sub_input = cx.subscribe_in(&input, window, Self::on_input_event);
        let sub_palette = cx.subscribe_in(&palette_input, window, Self::on_palette_input_event);
        let sub_courses = cx.subscribe_in(&courses_input, window, Self::on_courses_input_event);
        let sub_graph_input = cx.subscribe_in(&graph_input, window, Self::on_graph_input_event);
        let sub_plot = cx.subscribe(&graph_plot_view, Self::on_plot_view_event);

        let brand_icon = Arc::new(Image::from_bytes(ImageFormat::Png, BRAND_ICON_PNG.to_vec()));
        let solvers = SolversState::new(input_palette, window, cx);
        let proofs = ProofsState::new(input_palette, window, cx);

        Self {
            focus_handle: cx.focus_handle(),
            scroll_handle: ScrollHandle::new(),
            brand_icon,
            math_cache: RefCell::new(MathViewCache::new()),
            active_page,
            input,
            palette_input,
            graph_input,
            graph_plot_view,
            graph_studio: GraphStudioState::new(),
            graph_mode: GraphMode::Plot2D,
            fullscreen_plot: None,
            solvers,
            proofs,
            _subscriptions: vec![
                sub_input,
                sub_palette,
                sub_courses,
                sub_graph_input,
                sub_plot,
            ],
            bridge: WorkerBridge::new(),
            cells: Vec::new(),
            next_cell_id: 1,
            domain,
            angle,
            output_format: OutputFormat::Dual,
            decimal_setting,
            lang,
            locale,
            palette_open: false,
            palette_query: String::new(),
            palette_category: RefCategory::All,
            palette_selected_ref_id: None,
            courses_open: false,
            courses_input,
            courses_query: String::new(),
            courses_dept: None,
            prefs,
            keypad_open: true,
            keypad_tab: KeypadTab::Basic,
            current_file: None,
            read_only_doc: false,
            doc_title: "Untitled Worksheet".to_owned(),
            doc_definitions: Vec::new(),
            doc_assumptions: Vec::new(),
            doc_digits: 20,
            doc_extra: BTreeMap::new(),
            settings_extra: BTreeMap::new(),
            status_banner: None,
            live_server: None,
            live_active: false,
            live_scope_read: false,
            live_scope_append: false,
            live_scope_plot: false,
            live_token: String::new(),
            live_endpoint: default_live_endpoint(),
            live_queue: Arc::new(Mutex::new(Vec::new())),
            live_cells_snapshot: Arc::new(Mutex::new(Vec::new())),
            live_ai_seq: Arc::new(AtomicU64::new(1)),
            live_poll_gen: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns the bottom expression input entity so window startup can focus it immediately.
    pub(crate) fn input_entity(&self) -> Entity<ExprInput> {
        self.input.clone()
    }

    /// Configures a deterministic, reproducible desktop visual state for live DX11 QA captures
    /// (`--qa-view <name> [--qa-dark] [--qa-en]`). Never mutates saved user preferences.
    pub(crate) fn apply_qa_view(
        &mut self,
        view: QaView,
        dark: bool,
        force_en: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        cx.update_global::<AppTheme, _>(|t, _| t.set_spec(ThemeSpec::new(ThemeId::Defter, mode)));
        if force_en {
            self.lang = LangDto::En;
            self.locale = UiLocale::load(LangDto::En);
        }
        self.palette_open = false;
        self.courses_open = false;
        self.keypad_open = false;
        self.fullscreen_plot = None;
        self.status_banner = None;
        self.cells.clear();
        self.sync_input_appearances(cx);

        match view {
            QaView::Welcome => {
                self.active_page = AppPage::Worksheet;
                self.keypad_open = true;
                self.keypad_tab = KeypadTab::Basic;
            }
            QaView::Worksheet => {
                self.active_page = AppPage::Worksheet;
                self.keypad_open = true;
                self.keypad_tab = KeypadTab::Basic;
                self.submit_expression("sqrt(8) + 2", window, cx);
                self.submit_expression("diff(x^3 * sin(x), x)", window, cx);
                self.submit_expression("integrate(1/(1 + x^2), x, 0, inf)", window, cx);
                self.submit_expression("sin(x)", window, cx);
                if let Some(plot_cell_id) = self.cells.last().map(|c| c.id) {
                    self.dispatch_cell_action(
                        plot_cell_id,
                        &ChipAction::Plot2D {
                            var: "x".to_owned(),
                        },
                        cx,
                    );
                }
            }
            QaView::Keypad => {
                self.active_page = AppPage::Worksheet;
                self.submit_expression("integrate(1/(1 + x^2), x, 0, inf)", window, cx);
                self.keypad_open = true;
                self.keypad_tab = KeypadTab::Calculus;
                self.input.update(cx, |inp, cx| {
                    inp.set_text("integrate(cos(x), x, 0, pi/2)", window, cx);
                });
            }
            QaView::CtrlK => {
                self.active_page = AppPage::Worksheet;
                self.palette_open = true;
                let query = "integral";
                query.clone_into(&mut self.palette_query);
                self.palette_selected_ref_id =
                    search_math_reference(query).first().map(|entry| entry.id);
                self.palette_input.update(cx, |inp, cx| {
                    inp.set_text(query, window, cx);
                });
            }
            QaView::CtrlD => {
                self.active_page = AppPage::Worksheet;
                self.courses_open = true;
                self.courses_dept = None;
                self.courses_query.clear();
            }
            QaView::Graphing2d => {
                self.active_page = AppPage::Graphing;
                self.graph_mode = GraphMode::Plot2D;
                self.graph_studio.curves.clear();
                self.sync_graph_input_placeholder(cx);
                self.add_curve_to_graphing("sin(x)", Vec::new(), false, None, cx);
                self.add_curve_to_graphing("cos(2*x)/2", Vec::new(), false, None, cx);
                self.add_curve_to_graphing("r = 1 + cos(theta)", Vec::new(), false, None, cx);
            }
            QaView::Graphing3d => {
                self.active_page = AppPage::Graphing;
                self.switch_graph_mode(GraphMode::Plot3D, cx);
            }
            QaView::GraphingField => {
                self.active_page = AppPage::Graphing;
                self.switch_graph_mode(GraphMode::Field, cx);
            }
            QaView::GraphingComplex => {
                self.active_page = AppPage::Graphing;
                self.switch_graph_mode(GraphMode::Complex, cx);
            }
            QaView::SolversTriangle => {
                self.active_page = AppPage::Solvers;
                self.solvers.active_tool = SolverTool::Triangle;
                self.apply_triangle_preset(["7", "10", "", "30", "", ""], window, cx);
            }
            QaView::SolversMatrix => {
                self.active_page = AppPage::Solvers;
                self.solvers.active_tool = SolverTool::Matrix;
                self.apply_matrix_preset(
                    3,
                    &["4", "1", "2", "1", "3", "0", "2", "0", "5"],
                    window,
                    cx,
                );
                self.run_solver_matrix(MatrixOp::Det, cx);
            }
            QaView::ProofsTopology => {
                self.active_page = AppPage::Proofs;
                self.proofs.active_tab = ProofsTab::Topology;
                self.apply_topology_preset(3, "{}, {0}, {0, 1}, {0, 1, 2}", "{1}", window, cx);
            }
            QaView::ProofsVerdict => {
                self.active_page = AppPage::Proofs;
                self.proofs.active_tab = ProofsTab::Verifier;
                self.apply_verifier_claim_preset("x/x = 1", window, cx);
            }
        }
        cx.notify();
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn on_plot_view_event(
        &mut self,
        _: Entity<PlotView>,
        event: &PlotViewEvent,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            PlotViewEvent::CloseRequested => {
                self.fullscreen_plot = None;
                cx.notify();
            }
        }
    }

    fn on_graph_input_event(
        &mut self,
        _: &Entity<ExprInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let InputEvent::Submit(raw) = event {
            self.add_curve_to_graphing(raw, Vec::new(), false, Some(window), cx);
        }
    }

    fn sync_graph_input_placeholder(&self, cx: &mut Context<'_, Self>) {
        let placeholder = self.graph_mode.input_placeholder(self.lang == LangDto::Tr);
        self.graph_input.update(cx, |inp, cx| {
            inp.set_placeholder(placeholder, cx);
        });
    }

    fn activate_rich_graph(
        &mut self,
        mode: GraphMode,
        kind: SceneKind,
        expr: &str,
        cx: &mut Context<'_, Self>,
    ) {
        self.graph_mode = mode;
        self.sync_graph_input_placeholder(cx);
        self.graph_plot_view.update(cx, |pv, cx| {
            pv.set_rich_scene(kind, expr, cx);
        });
        cx.notify();
    }

    fn switch_graph_mode(&mut self, mode: GraphMode, cx: &mut Context<'_, Self>) {
        self.graph_mode = mode;
        self.sync_graph_input_placeholder(cx);
        match mode {
            GraphMode::Plot2D => self.sync_graph_studio_plot(cx),
            GraphMode::Plot3D => {
                self.graph_plot_view.update(cx, |pv, cx| {
                    pv.set_rich_scene(SceneKind::Surface3D, "x^2 - y^2", cx);
                });
            }
            GraphMode::Field => {
                self.graph_plot_view.update(cx, |pv, cx| {
                    pv.set_rich_scene(SceneKind::PhasePortrait, "[y, -sin(x)]", cx);
                });
            }
            GraphMode::Complex => {
                self.graph_plot_view.update(cx, |pv, cx| {
                    pv.set_rich_scene(SceneKind::DomainColoring, "(z^2 - 1)/(z^2 + 1)", cx);
                });
            }
        }
        cx.notify();
    }

    fn add_curve_to_graphing(
        &mut self,
        raw: &str,
        exact_roots: Vec<RootMarker>,
        switch_to_page: bool,
        window: Option<&Window>,
        cx: &mut Context<'_, Self>,
    ) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let mark = self.decimal_setting.resolved_mark(self.lang);
        let canonical = normalize_input_to_dot(trimmed, mark);
        if self.graph_mode != GraphMode::Plot2D && !switch_to_page {
            let (rich_kind, rich_expr) = match self.graph_mode {
                GraphMode::Plot3D => {
                    if canonical.starts_with('[') {
                        (SceneKind::Frenet3D, canonical.as_str())
                    } else {
                        (SceneKind::Surface3D, canonical.as_str())
                    }
                }
                GraphMode::Field => {
                    let lower = canonical.to_ascii_lowercase();
                    if let Some(rest) = lower
                        .strip_prefix("vec:")
                        .or_else(|| lower.strip_prefix("field:"))
                    {
                        let offset = canonical.len() - rest.len();
                        (SceneKind::VectorField, canonical[offset..].trim())
                    } else if canonical.contains("[[") {
                        (SceneKind::LpPolytope, canonical.as_str())
                    } else if canonical.starts_with('[') {
                        (SceneKind::PhasePortrait, canonical.as_str())
                    } else {
                        (SceneKind::ModularEC, canonical.as_str())
                    }
                }
                GraphMode::Complex => (SceneKind::DomainColoring, canonical.as_str()),
                GraphMode::Plot2D => unreachable!(),
            };
            self.graph_plot_view.update(cx, |pv, cx| {
                pv.set_rich_scene(rich_kind, rich_expr, cx);
            });
            let had_error = self.graph_plot_view.read(cx).error_message().is_some();
            if !had_error && let Some(w) = window {
                self.graph_input.update(cx, |inp, cx| inp.clear(w, cx));
            }
            cx.notify();
            return;
        }
        self.graph_mode = GraphMode::Plot2D;
        self.sync_graph_input_placeholder(cx);
        let parsed = parse(&canonical, &ParseConfig::default());
        let kind = if detect_polar_curve(&parsed.ast).is_some() {
            SceneKind::Polar2D
        } else {
            SceneKind::Curve2D
        };
        self.graph_studio
            .add_or_activate(&canonical, kind, exact_roots);
        self.sync_graph_studio_plot(cx);
        if let Some(w) = window {
            self.graph_input.update(cx, |inp, cx| inp.clear(w, cx));
        }
        if switch_to_page {
            self.active_page = AppPage::Graphing;
        }
        cx.notify();
    }

    fn open_in_graphing(
        &mut self,
        cfg: &PlotConfigDto,
        exact_roots: Vec<RootMarker>,
        cx: &mut Context<'_, Self>,
    ) {
        match cfg.kind {
            SceneKind::Curve2D | SceneKind::Polar2D => {
                self.graph_mode = GraphMode::Plot2D;
                self.sync_graph_input_placeholder(cx);
                self.graph_studio
                    .add_or_activate(&cfg.expr, cfg.kind, exact_roots);
                self.sync_graph_studio_plot(cx);
            }
            SceneKind::Surface3D | SceneKind::Frenet3D => {
                self.graph_mode = GraphMode::Plot3D;
                self.sync_graph_input_placeholder(cx);
                self.graph_plot_view.update(cx, |pv, cx| {
                    pv.apply_config(cfg, cx);
                });
            }
            SceneKind::VectorField
            | SceneKind::PhasePortrait
            | SceneKind::LpPolytope
            | SceneKind::ModularEC => {
                self.graph_mode = GraphMode::Field;
                self.sync_graph_input_placeholder(cx);
                self.graph_plot_view.update(cx, |pv, cx| {
                    pv.apply_config(cfg, cx);
                });
            }
            SceneKind::DomainColoring => {
                self.graph_mode = GraphMode::Complex;
                self.sync_graph_input_placeholder(cx);
                self.graph_plot_view.update(cx, |pv, cx| {
                    pv.apply_config(cfg, cx);
                });
            }
            other => {
                self.status_banner = Some(format!("Unsupported plot scene kind: {other:?}"));
                cx.notify();
                return;
            }
        }
        self.fullscreen_plot = None;
        self.active_page = AppPage::Graphing;
        cx.notify();
    }

    fn sync_graph_studio_plot(&self, cx: &mut Context<'_, Self>) {
        let specs = self.graph_studio.curves.clone();
        self.graph_plot_view.update(cx, |pv, cx| {
            pv.set_series(&specs, cx);
        });
    }

    fn open_fullscreen_plot(
        &mut self,
        cfg: &PlotConfigDto,
        exact_roots: Vec<RootMarker>,
        cx: &mut Context<'_, Self>,
    ) {
        let theme = cx.global::<AppTheme>().theme.clone();
        let labels = build_plot_labels(&self.locale);
        let mode = match self.angle {
            AngleDto::Deg => AngleMode::Degree,
            AngleDto::Rad => AngleMode::Radian,
        };
        let cfg_owned = cfg.clone();
        let view = cx.new(|cx| {
            let mut pv = PlotView::new(theme);
            pv.set_show_header(false, cx);
            pv.set_angle_mode(mode, cx);
            pv.set_labels(labels, cx);
            pv.apply_config_with_roots(&cfg_owned, exact_roots, cx);
            pv
        });
        self.fullscreen_plot = Some(FullscreenPlotOverlay {
            title: cfg.expr.clone(),
            kind: cfg.kind,
            view,
        });
        cx.notify();
    }

    /// Scrolls the worksheet smoothly to the bottom (immediately and once after layout settles)
    /// whenever a new cell, result, or expanded step drawer is added.
    fn scroll_to_bottom(&self, cx: &mut Context<'_, Self>) {
        self.scroll_handle.scroll_to_bottom();
        let handle = self.scroll_handle.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(24))
                .await;
            let _ = this.update(cx, |_, cx| {
                handle.scroll_to_bottom();
                cx.notify();
            });
        })
        .detach();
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
            InputEvent::Changed(_) => {
                // Trigger live 2D MathView preview refresh above the input dock.
                cx.notify();
            }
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
                self.palette_selected_ref_id = None;
                cx.notify();
            }
            InputEvent::Submit(_) => {
                let refs =
                    search_math_reference_by_category(&self.palette_query, self.palette_category);
                let active_ref = self
                    .palette_selected_ref_id
                    .and_then(|id| refs.iter().copied().find(|r| r.id == id))
                    .or_else(|| {
                        if self.palette_query.trim().is_empty() {
                            None
                        } else {
                            refs.first().copied()
                        }
                    });
                if let Some(entry) = active_ref {
                    self.insert_reference_template(entry, window, cx);
                    return;
                }
                if matches!(
                    self.palette_category,
                    RefCategory::All | RefCategory::Commands
                ) {
                    let items = self.filtered_palette_items();
                    if let Some(first) = items.into_iter().next() {
                        self.execute_palette_cmd(first.cmd, window, cx);
                    }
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

    fn on_open_courses(
        &mut self,
        _: &OpenCourses,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.toggle_courses(window, cx);
    }

    fn on_courses_input_event(
        &mut self,
        _: &Entity<ExprInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            InputEvent::Changed(text) => {
                self.courses_query.clone_from(text);
                cx.notify();
            }
            InputEvent::Submit(_) => {
                if let Some(first) = filter_courses(self.courses_dept, &self.courses_query).first()
                    && let Some(ex) = first.examples.first()
                {
                    self.run_course_example(ex.code, ex.action, window, cx);
                }
            }
            InputEvent::Cancel => {
                self.courses_open = false;
                window.focus(&self.input.focus_handle(cx), cx);
                cx.notify();
            }
        }
    }

    fn persist_prefs(&mut self, cx: &Context<'_, Self>) {
        self.prefs
            .set_theme_spec(cx.global::<AppTheme>().theme.spec());
        self.prefs.lang = self.lang;
        self.prefs.angle = self.angle;
        self.prefs.domain = self.domain;
        self.prefs.decimal_mark = match self.decimal_setting {
            DecimalSetting::Auto => PrefDecimalMark::Auto,
            DecimalSetting::Dot => PrefDecimalMark::Dot,
            DecimalSetting::Comma => PrefDecimalMark::Comma,
        };
        self.prefs.active_page = match self.active_page {
            AppPage::Worksheet => PrefPage::Worksheet,
            AppPage::Graphing => PrefPage::Graphing,
            AppPage::Solvers => PrefPage::Solvers,
            AppPage::Proofs => PrefPage::Proofs,
        };
        let snapshot = self.prefs.clone();
        cx.background_executor()
            .spawn(async move {
                save_default_prefs(&snapshot);
            })
            .detach();
    }

    fn on_cancel_action(
        &mut self,
        _: &CancelActiveJob,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.cancel_or_close(window, cx);
    }

    fn on_save_worksheet(
        &mut self,
        _: &SaveWorksheet,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.save_worksheet(cx);
    }

    fn on_open_worksheet(
        &mut self,
        _: &OpenWorksheet,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let path = self
            .current_file
            .clone()
            .unwrap_or_else(default_worksheet_path);
        self.open_worksheet_path(&path, cx);
    }

    /// Pulls any pan/zoom edits from inline cell plots back into each cell before saving.
    fn sync_active_plot_config(&mut self, cx: &Context<'_, Self>) {
        for cell in &mut self.cells {
            if let Some(pv) = &cell.inline_plot
                && let Some(cfg) = pv.read(cx).current_config()
            {
                cell.plot_config = Some(cfg);
            }
        }
    }

    /// Exports the current workspace to a deterministic `.mathrix` document (`ADR-0013`),
    /// preserving document metadata, note cells, definitions, assumptions, and unknown `extra` fields.
    pub(crate) fn to_worksheet_doc(&self) -> WorksheetDoc {
        let build_id = current_build_id();
        let decimal_display = match self.decimal_setting {
            DecimalSetting::Auto => DecimalDisplayDto::Auto,
            DecimalSetting::Dot => DecimalDisplayDto::Dot,
            DecimalSetting::Comma => DecimalDisplayDto::Comma,
        };
        let cells = self
            .cells
            .iter()
            .map(|c| {
                let cache = if c.kind == CellKindDto::Math {
                    c.solutions.last().and_then(|sol| {
                        let dto = sol.result.as_ref().ok()?;
                        let candidate = CellCacheDto {
                            build_id: build_id.to_owned(),
                            input_hash: hash_cell_input(&c.input_canonical),
                            exact_code: Some(dto.exact_code.clone()),
                            exact_unicode: Some(dto.exact_unicode.clone()),
                            decimal_guaranteed: dto.decimal_guaranteed.clone(),
                            ..CellCacheDto::default()
                        };
                        if candidate.is_valid_for(build_id, &c.input_canonical) {
                            Some(candidate)
                        } else {
                            None
                        }
                    })
                } else {
                    None
                };
                WorksheetCellDto {
                    id: c.stable_id.clone(),
                    kind: c.kind,
                    input_code: c.input_canonical.clone(),
                    note_markdown: c.note_markdown.clone(),
                    ai_authored: c.ai_authored,
                    plot: c.plot_config.clone(),
                    cache,
                    extra: c.extra.clone(),
                }
            })
            .collect();

        WorksheetDoc {
            title: self.doc_title.clone(),
            settings: WorksheetSettingsDto {
                angle: self.angle,
                domain: self.domain,
                decimal_display,
                digits: self.doc_digits,
                extra: self.settings_extra.clone(),
            },
            definitions: self.doc_definitions.clone(),
            assumptions: self.doc_assumptions.clone(),
            cells,
            extra: self.doc_extra.clone(),
            ..WorksheetDoc::default()
        }
    }

    /// Atomically saves the current worksheet as `.mathrix` on a background executor thread so
    /// disk fsync and Windows sharing-violation retries NEVER block the 120 FPS GPUI UI thread.
    pub(crate) fn save_worksheet(&mut self, cx: &mut Context<'_, Self>) {
        if self.read_only_doc {
            self.status_banner = Some(
                self.locale
                    .get(
                        "file.read_only_newer",
                        "Opened read-only: file format version is newer than this MathRix build",
                    )
                    .to_owned(),
            );
            cx.notify();
            return;
        }
        self.sync_active_plot_config(cx);
        let target = self
            .current_file
            .clone()
            .unwrap_or_else(default_worksheet_path);
        let doc = self.to_worksheet_doc();
        self.status_banner = Some(
            self.locale
                .get("file.saving", "Saving worksheet…")
                .to_owned(),
        );
        cx.notify();

        let target_bg = target.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { save_worksheet_atomic(&target_bg, &doc) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                match res {
                    Ok(()) => {
                        ws.current_file = Some(target.clone());
                        ws.prefs.record_recent_worksheet(&target);
                        ws.persist_prefs(cx);
                        let tpl = ws.locale.get("file.saved_path", "Saved to {path}");
                        ws.status_banner =
                            Some(tpl.replace("{path}", &target.display().to_string()));
                    }
                    Err(err) => {
                        let tpl = ws
                            .locale
                            .get("file.save_error", "Could not save worksheet: {reason}");
                        ws.status_banner = Some(tpl.replace("{reason}", &err.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a `.mathrix` worksheet on a background executor thread **without evaluating any cell
    /// or sampling any plot** (`ADR-0013` DoS-by-document safe).
    pub(crate) fn open_worksheet_path(&mut self, path: &Path, cx: &mut Context<'_, Self>) {
        let path_owned = path.to_path_buf();
        let build_id = current_build_id().to_owned();
        self.status_banner = Some(
            self.locale
                .get("file.opening", "Opening worksheet…")
                .to_owned(),
        );
        cx.notify();

        let path_bg = path_owned.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { load_worksheet(&path_bg, &build_id) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                match res {
                    Ok(parsed) => {
                        ws.current_file = Some(path_owned.clone());
                        ws.prefs.record_recent_worksheet(&path_owned);
                        ws.persist_prefs(cx);
                        ws.read_only_doc = parsed.read_only;
                        ws.doc_title = parsed.doc.title;
                        ws.doc_definitions = parsed.doc.definitions;
                        ws.doc_assumptions = parsed.doc.assumptions;
                        ws.doc_digits = parsed.doc.settings.digits.clamp(1, 10_000);
                        ws.doc_extra = parsed.doc.extra;
                        ws.settings_extra = parsed.doc.settings.extra;
                        ws.angle = parsed.doc.settings.angle;
                        ws.domain = parsed.doc.settings.domain;
                        ws.decimal_setting = match parsed.doc.settings.decimal_display {
                            DecimalDisplayDto::Auto => DecimalSetting::Auto,
                            DecimalDisplayDto::Dot => DecimalSetting::Dot,
                            DecimalDisplayDto::Comma => DecimalSetting::Comma,
                        };
                        ws.sync_plot_angle(cx);
                        ws.cells.clear();
                        ws.fullscreen_plot = None;
                        ws.next_cell_id = 1;

                        for cell_dto in parsed.doc.cells {
                            let id = ws.next_cell_id;
                            ws.next_cell_id += 1;
                            let parsed_expr =
                                parse(&cell_dto.input_code, &ParseConfig::default());
                            let classification = classify(&parsed_expr.ast);
                            let default_action = choose_default_runnable_action(&classification);
                            let mut solutions = Vec::new();
                            if cell_dto.kind == CellKindDto::Math
                                && let Some(cache) = cell_dto.cache
                            {
                                solutions.push(SolutionEntry {
                                    action_label: ws
                                        .locale
                                        .get("cell.cached_badge", "From cache")
                                        .to_owned(),
                                    result: Ok(ResultDto {
                                        exact_code: cache.exact_code.unwrap_or_default(),
                                        exact_unicode: cache.exact_unicode.unwrap_or_default(),
                                        decimal_guaranteed: cache.decimal_guaranteed,
                                        ..ResultDto::default()
                                    }),
                                    steps_expanded: false,
                                    from_cache: true,
                                    domain: ws.domain,
                                    angle: ws.angle,
                                });
                            }
                            let stable_id = if cell_dto.id.is_empty() {
                                format!("cell-{id:04}")
                            } else {
                                cell_dto.id
                            };
                            let is_math = cell_dto.kind == CellKindDto::Math;
                            ws.cells.push(WorksheetCell {
                                id,
                                stable_id,
                                kind: cell_dto.kind,
                                input_raw: cell_dto.input_code.clone(),
                                input_canonical: cell_dto.input_code,
                                note_markdown: cell_dto.note_markdown,
                                classification,
                                solutions,
                                status: CellStatus::Idle,
                                stale: false,
                                overflow_open: false,
                                last_action: is_math.then_some(default_action),
                                ai_authored: cell_dto.ai_authored,
                                plot_config: cell_dto.plot,
                                inline_plot: None,
                                extra: cell_dto.extra,
                            });
                        }

                        // ADR-0013 zero-eval-on-open: NEVER evaluate CAS or compile/sample plot
                        // expressions automatically during open; plots remain passive until clicked.
                        ws.status_banner = Some(if parsed.read_only {
                            ws.locale
                                .get(
                                    "file.read_only_newer",
                                    "Opened read-only: file format version is newer than this MathRix build",
                                )
                                .to_owned()
                        } else {
                            ws.locale
                                .get(
                                    "file.opened_no_eval",
                                    "Worksheet loaded (not evaluated — press Update all to recompute)",
                                )
                                .to_owned()
                        });
                        ws.refresh_live_snapshot();
                    }
                    Err(err) => {
                        let tpl = ws
                            .locale
                            .get("file.open_error", "Could not open worksheet: {reason}");
                        ws.status_banner = Some(tpl.replace("{reason}", &err.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_live_ai(&mut self, cx: &mut Context<'_, Self>) {
        if self.live_active {
            self.disconnect_live_ai(cx);
            return;
        }
        let Ok(token) = generate_session_token() else {
            let tpl = self
                .locale
                .get("live.start_error", "Could not start Live AI: {reason}");
            self.status_banner = Some(tpl.replace("{reason}", "CSPRNG error"));
            cx.notify();
            return;
        };
        let endpoint = default_live_endpoint();
        let cfg = LiveGateConfig {
            enabled: true,
            read_worksheet: true,
            append_cell: true,
            render_plot_scene: true,
            token: token.clone(),
            endpoint: endpoint.clone(),
            last_client: None,
        };
        self.refresh_live_snapshot();
        let queue = Arc::clone(&self.live_queue);
        let snap = Arc::clone(&self.live_cells_snapshot);
        let ai_seq = Arc::clone(&self.live_ai_seq);
        let handler: mathrix_mcp::live_ipc::LiveActionHandler =
            Arc::new(move |action, _client| match action {
                LiveAction::ReadWorksheet => {
                    let cells = snap.lock().map(|g| g.clone()).unwrap_or_default();
                    LiveResponse {
                        protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                        applied: true,
                        cells: Some(cells),
                        ..LiveResponse::default()
                    }
                }
                LiveAction::AppendCell { input_code } => {
                    let trimmed = input_code.trim();
                    if trimmed.is_empty() {
                        return LiveResponse::err("append_cell `input_code` must be non-empty");
                    }
                    let Ok(mut q) = queue.lock() else {
                        return LiveResponse::err("live AI queue lock poisoned");
                    };
                    if q.len() >= MAX_LIVE_QUEUE {
                        return LiveResponse::err("live AI event queue is full");
                    }
                    let seq = ai_seq.fetch_add(1, Ordering::Relaxed);
                    let stable_id = format!("ai-cell-{seq:04}");
                    q.push(IncomingLiveEvent::AppendCell {
                        stable_id: stable_id.clone(),
                        input_code: trimmed.to_owned(),
                    });
                    LiveResponse {
                        protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                        applied: true,
                        cell_id: Some(stable_id),
                        ..LiveResponse::default()
                    }
                }
                LiveAction::RenderPlotScene { config } => {
                    if config.expr.trim().is_empty() {
                        return LiveResponse::err("render_plot_scene `expr` must be non-empty");
                    }
                    let Ok(mut q) = queue.lock() else {
                        return LiveResponse::err("live AI queue lock poisoned");
                    };
                    if q.len() >= MAX_LIVE_QUEUE {
                        return LiveResponse::err("live AI event queue is full");
                    }
                    let scene_tag = match config.kind {
                        SceneKind::Curve2D => "curve_2d",
                        SceneKind::Polar2D => "polar_2d",
                        SceneKind::Surface3D => "surface_3d",
                        SceneKind::Frenet3D => "frenet_3d",
                        SceneKind::VectorField => "vector_field",
                        SceneKind::PhasePortrait => "phase_portrait",
                        SceneKind::DomainColoring => "domain_coloring",
                        SceneKind::LpPolytope => "lp_polytope",
                        SceneKind::ModularEC => "modular_ec",
                        other => {
                            return LiveResponse::err(format!(
                                "unsupported plot scene kind `{other:?}`"
                            ));
                        }
                    }
                    .to_owned();
                    q.push(IncomingLiveEvent::RenderPlotScene { config });
                    LiveResponse {
                        protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
                        applied: true,
                        scene_id: Some(scene_tag),
                        ..LiveResponse::default()
                    }
                }
            });

        match LiveServer::start(cfg, handler) {
            Ok(server) => {
                self.live_server = Some(server);
                self.live_active = true;
                self.live_scope_read = true;
                self.live_scope_append = true;
                self.live_scope_plot = true;
                self.live_token = token;
                self.live_endpoint = endpoint;
                let poll_flag = Arc::new(AtomicBool::new(true));
                self.live_poll_gen = Arc::clone(&poll_flag);
                Self::spawn_live_event_poller(poll_flag, cx);
                let tpl = self
                    .locale
                    .get("live.connected", "Live AI listening on {pipe}");
                self.status_banner = Some(tpl.replace("{pipe}", &self.live_endpoint));
            }
            Err(err) => {
                let tpl = self
                    .locale
                    .get("live.start_error", "Could not start Live AI: {reason}");
                self.status_banner = Some(tpl.replace("{reason}", &err.to_string()));
            }
        }
        cx.notify();
    }

    fn toggle_live_scope(&mut self, scope: LiveScope, cx: &mut Context<'_, Self>) {
        let next = match scope {
            LiveScope::ReadWorksheet => {
                self.live_scope_read = !self.live_scope_read;
                self.live_scope_read
            }
            LiveScope::AppendCell => {
                self.live_scope_append = !self.live_scope_append;
                self.live_scope_append
            }
            LiveScope::RenderPlotScene => {
                self.live_scope_plot = !self.live_scope_plot;
                self.live_scope_plot
            }
        };
        if let Some(srv) = &self.live_server {
            srv.gate().set_scope(scope, next);
        }
        cx.notify();
    }

    fn disconnect_live_ai(&mut self, cx: &mut Context<'_, Self>) {
        self.live_poll_gen.store(false, Ordering::Release);
        if let Some(mut srv) = self.live_server.take() {
            // Wake the overlapped IPC listener immediately, then finish joining off the UI thread.
            srv.request_shutdown();
            cx.background_executor()
                .spawn(async move {
                    srv.shutdown();
                })
                .detach();
        }
        self.live_active = false;
        self.live_scope_read = false;
        self.live_scope_append = false;
        self.live_scope_plot = false;
        self.live_token.clear();
        self.status_banner = Some(
            self.locale
                .get("live.disconnected", "Live AI disconnected")
                .to_owned(),
        );
        cx.notify();
    }

    fn copy_live_token(&mut self, cx: &mut Context<'_, Self>) {
        if self.live_active && !self.live_token.is_empty() {
            #[cfg(windows)]
            let snippet = format!(
                "$env:MATHRIX_LIVE_PIPE='{}'; $env:MATHRIX_LIVE_TOKEN='{}'",
                self.live_endpoint, self.live_token
            );
            #[cfg(not(windows))]
            let snippet = format!(
                "export MATHRIX_LIVE_PIPE='{}' MATHRIX_LIVE_TOKEN='{}'",
                self.live_endpoint, self.live_token
            );
            cx.write_to_clipboard(ClipboardItem::new_string(snippet));
            self.status_banner = Some(
                self.locale
                    .get("live.token_copied", "Token copied")
                    .to_owned(),
            );
            cx.notify();
        }
    }

    fn spawn_live_event_poller(active: Arc<AtomicBool>, cx: &mut Context<'_, Self>) {
        cx.spawn(async move |this, cx| {
            while active.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                if !active.load(Ordering::Acquire) {
                    break;
                }
                let ok = this
                    .update(cx, |ws, cx| {
                        ws.drain_live_events(cx);
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();
    }

    fn drain_live_events(&mut self, cx: &mut Context<'_, Self>) {
        let events: Vec<IncomingLiveEvent> = {
            let Ok(mut q) = self.live_queue.lock() else {
                return;
            };
            if q.is_empty() {
                return;
            }
            std::mem::take(&mut *q)
        };
        for ev in events {
            match ev {
                IncomingLiveEvent::AppendCell {
                    stable_id,
                    input_code,
                } => {
                    self.append_ai_cell(stable_id, &input_code, cx);
                }
                IncomingLiveEvent::RenderPlotScene { config } => {
                    self.open_in_graphing(&config, Vec::new(), cx);
                }
            }
        }
        self.refresh_live_snapshot();
        cx.notify();
    }

    fn append_ai_cell(&mut self, stable_id: String, input_code: &str, cx: &mut Context<'_, Self>) {
        let trimmed = input_code.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let parsed = parse(&trimmed, &ParseConfig::default());
        let classification = classify(&parsed.ast);
        let default_action = choose_default_runnable_action(&classification);
        let cell_id = self.next_cell_id;
        self.next_cell_id += 1;
        self.cells.push(WorksheetCell {
            id: cell_id,
            stable_id,
            kind: CellKindDto::Math,
            input_raw: trimmed.clone(),
            input_canonical: trimmed,
            note_markdown: None,
            classification,
            solutions: Vec::new(),
            status: CellStatus::Idle,
            stale: false,
            overflow_open: false,
            last_action: Some(default_action.clone()),
            ai_authored: true,
            plot_config: None,
            inline_plot: None,
            extra: BTreeMap::new(),
        });
        self.dispatch_cell_action(cell_id, &default_action, cx);
        self.scroll_to_bottom(cx);
    }

    fn refresh_live_snapshot(&self) {
        if let Ok(mut snap) = self.live_cells_snapshot.lock() {
            *snap = self
                .cells
                .iter()
                .map(|c| {
                    let last_ok = c.solutions.last().and_then(|s| s.result.as_ref().ok());
                    LiveCellSummary {
                        id: c.stable_id.clone(),
                        input_code: c.input_canonical.clone(),
                        exact_code: last_ok.map(|r| r.exact_code.clone()),
                        decimal_guaranteed: last_ok.and_then(|r| r.decimal_guaranteed.clone()),
                        ai_authored: c.ai_authored,
                    }
                })
                .collect();
        }
    }

    fn sync_plot_angle(&self, cx: &mut Context<'_, Self>) {
        let mode = match self.angle {
            AngleDto::Deg => AngleMode::Degree,
            AngleDto::Rad => AngleMode::Radian,
        };
        self.graph_plot_view.update(cx, |pv, cx| {
            pv.set_angle_mode(mode, cx);
        });
        for cell in &self.cells {
            if let Some(pv) = &cell.inline_plot {
                pv.update(cx, |pv, cx| pv.set_angle_mode(mode, cx));
            }
        }
        if let Some(fs) = &self.fullscreen_plot {
            fs.view.update(cx, |pv, cx| pv.set_angle_mode(mode, cx));
        }
    }

    /// Attaches or updates a compact inline [`PlotView`] directly inside `cell_id`'s result card
    /// (zero cramped side panel!).
    fn attach_inline_plot(
        &mut self,
        cell_id: u64,
        cfg: &PlotConfigDto,
        roots: Vec<RootMarker>,
        cx: &mut Context<'_, Self>,
    ) {
        let theme = cx.global::<AppTheme>().theme.clone();
        let labels = build_plot_labels(&self.locale);
        let mode = match self.angle {
            AngleDto::Deg => AngleMode::Degree,
            AngleDto::Rad => AngleMode::Radian,
        };
        if let Some(cell) = self.cells.iter_mut().find(|c| c.id == cell_id) {
            cell.plot_config = Some(cfg.clone());
            if let Some(existing) = &cell.inline_plot {
                let cfg_owned = cfg.clone();
                existing.update(cx, |pv, cx| {
                    pv.set_angle_mode(mode, cx);
                    pv.apply_config_with_roots(&cfg_owned, roots, cx);
                });
            } else {
                let cfg_owned = cfg.clone();
                let pv = cx.new(|cx| {
                    let mut p = PlotView::new(theme);
                    p.set_show_header(false, cx);
                    p.set_angle_mode(mode, cx);
                    p.set_labels(labels, cx);
                    p.apply_config_with_roots(&cfg_owned, roots, cx);
                    p
                });
                cell.inline_plot = Some(pv);
            }
        }
        cx.notify();
    }

    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.courses_open = false;
            self.palette_query.clear();
            self.palette_category = RefCategory::All;
            self.palette_selected_ref_id = None;
            self.palette_input.update(cx, |inp, cx| {
                inp.clear(window, cx);
            });
            window.focus(&self.palette_input.focus_handle(cx), cx);
        } else {
            window.focus(&self.input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn toggle_courses(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.courses_open = !self.courses_open;
        if self.courses_open {
            self.palette_open = false;
            self.courses_query.clear();
            self.courses_input.update(cx, |inp, cx| {
                inp.clear(window, cx);
            });
            window.focus(&self.courses_input.focus_handle(cx), cx);
        } else {
            window.focus(&self.input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn run_course_example(
        &mut self,
        code: &str,
        action: CourseExampleAction,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.courses_open = false;
        match action {
            CourseExampleAction::Worksheet => {
                self.active_page = AppPage::Worksheet;
                self.persist_prefs(cx);
                self.submit_expression(code, window, cx);
                window.focus(&self.input.focus_handle(cx), cx);
            }
            CourseExampleAction::Graph2D => {
                let cfg = PlotConfigDto {
                    kind: SceneKind::Curve2D,
                    expr: code.to_owned(),
                    ..PlotConfigDto::default()
                };
                self.open_in_graphing(&cfg, Vec::new(), cx);
                self.persist_prefs(cx);
            }
            CourseExampleAction::GraphPolar => {
                let cfg = PlotConfigDto {
                    kind: SceneKind::Polar2D,
                    expr: code.to_owned(),
                    ..PlotConfigDto::default()
                };
                self.open_in_graphing(&cfg, Vec::new(), cx);
                self.persist_prefs(cx);
            }
        }
        cx.notify();
    }

    fn insert_reference_template(
        &mut self,
        entry: &'static MathReferenceEntry,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.palette_open = false;
        self.active_page = AppPage::Worksheet;
        self.persist_prefs(cx);
        self.input.update(cx, |inp, cx| {
            inp.set_template(entry.template, window, cx);
        });
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn try_reference_example(
        &mut self,
        entry: &'static MathReferenceEntry,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.palette_open = false;
        self.active_page = AppPage::Worksheet;
        self.persist_prefs(cx);
        self.submit_expression(entry.example, window, cx);
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn open_interactive_target(&mut self, target: InteractiveTarget, cx: &mut Context<'_, Self>) {
        self.palette_open = false;
        match target {
            InteractiveTarget::Solver(tool) => self.open_solver_tool(tool, cx),
            InteractiveTarget::Proof(tab) => self.open_proofs_tab(tab, cx),
        }
        self.persist_prefs(cx);
    }

    fn cancel_or_close(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.fullscreen_plot.is_some() {
            self.fullscreen_plot = None;
            window.focus(&self.input.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        if self.courses_open {
            self.courses_open = false;
            window.focus(&self.input.focus_handle(cx), cx);
            cx.notify();
            return;
        }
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
                "Type math, e.g. sqrt(8)+2 or sin(x)...",
            )
            .to_owned();
        let pal_placeholder = self
            .locale
            .get(
                "topbar.command_palette",
                "Command Palette — search operations, templates, themes...",
            )
            .to_owned();

        let graph_placeholder = self.graph_mode.input_placeholder(self.lang == LangDto::Tr);
        let decimal_mark = self.decimal_setting.resolved_mark(self.lang);
        self.input.update(cx, |inp, cx| {
            inp.set_appearance(pal, placeholder, cx);
            inp.set_math_context(theme.clone(), decimal_mark, cx);
        });
        self.palette_input.update(cx, |inp, cx| {
            inp.set_appearance(pal, pal_placeholder, cx);
        });
        let courses_placeholder = if self.lang == LangDto::Tr {
            "34 derste ara: sayılar, analiz, integral, kriptografi, geometri…"
        } else {
            "Search 34 courses: number theory, analysis, integral, cryptography…"
        };
        self.courses_input.update(cx, |inp, cx| {
            inp.set_appearance(pal, courses_placeholder, cx);
        });
        self.graph_input.update(cx, |inp, cx| {
            inp.set_appearance(pal, graph_placeholder, cx);
        });
        self.solvers.sync_palette(pal, cx);
        self.proofs.sync_palette(pal, cx);
        let plot_labels = build_plot_labels(&self.locale);
        let plot_angle = match self.angle {
            AngleDto::Deg => AngleMode::Degree,
            AngleDto::Rad => AngleMode::Radian,
        };
        self.graph_plot_view.update(cx, |pv, cx| {
            pv.set_theme(theme.clone(), cx);
            pv.set_angle_mode(plot_angle, cx);
            pv.set_labels(plot_labels.clone(), cx);
        });
        for cell in &self.cells {
            if let Some(pv) = &cell.inline_plot {
                pv.update(cx, |pv, cx| {
                    pv.set_theme(theme.clone(), cx);
                    pv.set_angle_mode(plot_angle, cx);
                    pv.set_labels(plot_labels.clone(), cx);
                });
            }
        }
        if let Some(fs) = &self.fullscreen_plot {
            fs.view.update(cx, |pv, cx| {
                pv.set_theme(theme, cx);
                pv.set_angle_mode(plot_angle, cx);
                pv.set_labels(plot_labels, cx);
            });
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
        self.persist_prefs(cx);
        cx.notify();
    }

    fn toggle_angle(&mut self, cx: &mut Context<'_, Self>) {
        self.angle = match self.angle {
            AngleDto::Deg => AngleDto::Rad,
            AngleDto::Rad => AngleDto::Deg,
        };
        self.sync_plot_angle(cx);
        self.persist_prefs(cx);
        cx.notify();
    }

    fn switch_to_radians_and_rerun(&mut self, cell_id: u64, cx: &mut Context<'_, Self>) {
        self.angle = AngleDto::Rad;
        self.sync_plot_angle(cx);
        self.persist_prefs(cx);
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
        self.persist_prefs(cx);
        cx.notify();
    }

    fn cycle_theme(&mut self, cx: &mut Context<'_, Self>) {
        cx.update_global::<AppTheme, _>(|t, _| t.cycle_next());
        self.sync_input_appearances(cx);
        self.persist_prefs(cx);
        cx.notify();
    }

    fn set_theme(&mut self, spec: ThemeSpec, cx: &mut Context<'_, Self>) {
        cx.update_global::<AppTheme, _>(|t, _| t.set_spec(spec));
        self.sync_input_appearances(cx);
        self.persist_prefs(cx);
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

    pub(crate) fn submit_expression(
        &mut self,
        raw: &str,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let trimmed = raw.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        if trimmed.contains(SLOT_PLACEHOLDER) {
            self.input.update(cx, |inp, cx| {
                inp.select_first_slot(window, cx);
            });
            self.status_banner = Some(if self.lang == LangDto::Tr {
                "Vurgulanan □ kutusunu doldurun (sonraki kutuya geçmek için Tab).".to_owned()
            } else {
                "Fill in the highlighted □ placeholder (press Tab for the next slot).".to_owned()
            });
            cx.notify();
            return;
        }

        let mark = self.decimal_setting.resolved_mark(self.lang);
        let canonical = normalize_input_to_dot(&trimmed, mark);
        let parsed = parse(&canonical, &ParseConfig::default());
        let classification = classify(&parsed.ast);

        let cell_id = self.next_cell_id;
        self.next_cell_id += 1;

        let default_action = choose_default_runnable_action(&classification);

        self.cells.push(WorksheetCell {
            id: cell_id,
            stable_id: format!("cell-{cell_id:04}"),
            kind: CellKindDto::Math,
            input_raw: trimmed,
            input_canonical: canonical,
            note_markdown: None,
            classification,
            solutions: Vec::new(),
            status: CellStatus::Idle,
            stale: false,
            overflow_open: false,
            last_action: Some(default_action.clone()),
            ai_authored: false,
            plot_config: None,
            inline_plot: None,
            extra: BTreeMap::new(),
        });

        self.input.update(cx, |inp, cx| {
            inp.clear(window, cx);
        });

        self.refresh_live_snapshot();
        self.dispatch_cell_action(cell_id, &default_action, cx);
        self.scroll_to_bottom(cx);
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
            self.persist_prefs(cx);
            let rerun_action = self
                .cells
                .iter()
                .find(|c| c.id == cell_id)
                .and_then(|c| c.last_action.clone())
                .unwrap_or(ChipAction::Evaluate);
            self.dispatch_cell_action(cell_id, &rerun_action, cx);
            return;
        }
        if matches!(
            action,
            ChipAction::Plot2D { .. } | ChipAction::PlotPolar2D { .. }
        ) {
            let kind = match action {
                ChipAction::PlotPolar2D { .. } => SceneKind::Polar2D,
                _ => SceneKind::Curve2D,
            };
            let unsupported_plot_msg = self
                .locale
                .get("plot.unsupported_scene", "Unsupported plot scene type")
                .to_owned();
            let plot_target = {
                let Some(cell) = self.cells.iter_mut().find(|c| c.id == cell_id) else {
                    return;
                };
                if kind == SceneKind::Curve2D
                    && matches!(
                        cell.classification.kind,
                        InputKind::Point2D | InputKind::Ode | InputKind::DefiniteIntegral
                    )
                {
                    cell.stale = false;
                    Err(unsupported_plot_msg)
                } else {
                    // For `diff(...)`, plot the computed symbolic derivative if available!
                    let expr = if kind == SceneKind::Curve2D
                        && cell.classification.kind == InputKind::DerivativeCall
                    {
                        cell.solutions
                            .iter()
                            .rev()
                            .find_map(|s| s.result.as_ref().ok().map(|r| r.exact_code.clone()))
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| cell.input_canonical.clone())
                    } else {
                        cell.input_canonical.clone()
                    };
                    let roots = extract_solver_root_markers(cell);
                    let cfg = match &cell.plot_config {
                        Some(existing) if existing.kind == kind && existing.expr == expr => {
                            existing.clone()
                        }
                        _ => PlotConfigDto {
                            kind,
                            expr,
                            ..PlotConfigDto::default()
                        },
                    };
                    cell.plot_config = Some(cfg.clone());
                    cell.stale = false;
                    cell.last_action = Some(action.clone());
                    Ok((cfg, roots))
                }
            };
            match plot_target {
                Ok((cfg, roots)) => {
                    self.attach_inline_plot(cell_id, &cfg, roots, cx);
                    if self.cells.last().is_some_and(|c| c.id == cell_id) {
                        self.scroll_to_bottom(cx);
                    }
                }
                Err(msg) => {
                    self.status_banner = Some(msg);
                    cx.notify();
                }
            }
            return;
        }

        let action_label = self.format_action_title(action);
        let stub_msg = self
            .locale
            .get("palette.stub_upcoming", "Scheduled for a later milestone")
            .to_owned();
        let Some(cell) = self.cells.iter_mut().find(|c| c.id == cell_id) else {
            return;
        };

        let canonical = cell.input_canonical.clone();

        let opts = EvalOpts {
            digits: self.doc_digits.clamp(1, 10_000),
            steps: StepLevelDto::Student,
            angle: self.angle,
            domain: self.domain,
            lang: self.lang,
            goal: match action {
                ChipAction::Expand => GoalDto::Expand,
                _ => GoalDto::Auto,
            },
        };

        let job_domain = self.domain;
        let job_angle = self.angle;
        let body = match build_request_body(&canonical, action, opts, &stub_msg) {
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
                    from_cache: false,
                    domain: job_domain,
                    angle: job_angle,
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
                        let solved_roots_plot = if let Ok(dto) = &resp.result
                            && let Some(solve) = &dto.solve
                            && solve.kind == SolutionSetKindDto::Finite
                            && !solve.solutions_code.is_empty()
                        {
                            Some(cell.input_canonical.clone())
                        } else {
                            None
                        };
                        cell.solutions.push(SolutionEntry {
                            action_label,
                            result: resp.result,
                            steps_expanded: false,
                            from_cache: false,
                            domain: job_domain,
                            angle: job_angle,
                        });
                        cell.status = CellStatus::Done;
                        let roots = extract_solver_root_markers(cell);
                        if let Some(expr) = solved_roots_plot
                            && !roots.is_empty()
                        {
                            let cfg = PlotConfigDto {
                                kind: SceneKind::Curve2D,
                                expr,
                                ..PlotConfigDto::default()
                            };
                            ws.attach_inline_plot(cell_id, &cfg, roots, cx);
                        }
                    }
                    let is_last = ws.cells.last().is_some_and(|c| c.id == cell_id);
                    if is_last {
                        ws.scroll_to_bottom(cx);
                    }
                    ws.refresh_live_snapshot();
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
            ChipAction::Integrate { .. } => {
                self.locale.get("chips.integral", "Integral").to_owned()
            }
            ChipAction::Limit { .. } => self.locale.get("chips.limit", "Limit").to_owned(),
            ChipAction::TaylorSeries { .. } => {
                self.locale.get("chips.taylor", "Taylor Series").to_owned()
            }
            ChipAction::Factor => self.locale.get("chips.factor", "Factor").to_owned(),
            ChipAction::PolarSlope { .. } => self
                .locale
                .get("chips.polar_slope", "Slope dy/dx")
                .to_owned(),
            ChipAction::PolarArea { .. } => {
                self.locale.get("chips.polar_area", "Polar Area").to_owned()
            }
            ChipAction::PolarToCartesian => self
                .locale
                .get("chips.polar_to_cartesian", "To Cartesian")
                .to_owned(),
            ChipAction::PlotPolar2D { .. } => {
                self.locale.get("chips.polar_plot", "Plot Polar").to_owned()
            }
            ChipAction::Plot2D { .. } => self.locale.get("chips.plot_2d", "Plot 2D").to_owned(),
            ChipAction::Solve { var } => self
                .locale
                .get("chips.solve_for", "Solve for {var}")
                .replace("{var}", var),
            ChipAction::IsPrime => self.locale.get("chips.is_prime", "Is Prime?").to_owned(),
            ChipAction::PrimeFactors => self
                .locale
                .get("chips.prime_factors", "Prime Factors")
                .to_owned(),
            ChipAction::Totient => self.locale.get("chips.totient", "φ(n) Totient").to_owned(),
            ChipAction::Divisors => self.locale.get("chips.divisors", "Divisors").to_owned(),
            ChipAction::Det => self.locale.get("chips.det", "det(A)").to_owned(),
            ChipAction::MatInv => self.locale.get("chips.mat_inv", "A⁻¹").to_owned(),
            ChipAction::Rref => self.locale.get("chips.rref", "RREF").to_owned(),
            ChipAction::Eig => self.locale.get("chips.eig", "eig(A)").to_owned(),
            ChipAction::SolveOde => self.locale.get("chips.solve_ode", "Solve ODE").to_owned(),
            ChipAction::ComputeInComplex => self
                .locale
                .get("warnings.compute_in_complex", "Compute in ℂ")
                .to_owned(),
            ChipAction::SwitchToRadians => self
                .locale
                .get("warnings.switch_to_rad", "Switch to Radians")
                .to_owned(),
        }
    }

    fn error_kind_label(&self, kind: ErrorKind) -> String {
        match kind {
            ErrorKind::Syntax => self.locale.get("errors.syntax", "Syntax error"),
            ErrorKind::Domain => self.locale.get("errors.domain", "Domain error"),
            ErrorKind::Unsupported => self
                .locale
                .get("errors.unsupported", "Unsupported operation"),
            ErrorKind::Cancelled => self.locale.get("errors.cancelled", "Cancelled"),
            ErrorKind::Timeout => self.locale.get("errors.timeout", "Time limit exceeded"),
            ErrorKind::MemoryLimit => self.locale.get("errors.memory", "Memory limit exceeded"),
            ErrorKind::BackendUnavailable => self.locale.get("errors.worker", "Worker error"),
            ErrorKind::Internal => self.locale.get("errors.internal", "Engine error"),
        }
        .to_owned()
    }

    fn filtered_palette_items(&self) -> Vec<PaletteItem> {
        let is_tr = self.lang == LangDto::Tr;
        let hint_solve = self
            .locale
            .get("palette.hint_solve", "Solve equation")
            .to_owned();
        let hint_plot = self.locale.get("palette.hint_plot", "Plot 2D").to_owned();
        let hint_diff = self
            .locale
            .get("palette.hint_diff", "Differentiate")
            .to_owned();
        let hint_eval = self.locale.get("palette.hint_eval", "Evaluate").to_owned();
        let hint_live = self.locale.get("palette.hint_live", "Live IPC").to_owned();
        let hint_theme = self.locale.get("topbar.theme", "Theme").to_owned();
        let hint_mode = if is_tr { "Mod" } else { "Mode" }.to_owned();
        let all = vec![
            PaletteItem {
                title: if is_tr {
                    "Denklem çöz: x^2 - 4*x + 2 = 0".to_owned()
                } else {
                    "Solve quadratic: x^2 - 4*x + 2 = 0".to_owned()
                },
                hint: hint_solve,
                cmd: PaletteCmd::RunExpr("x^2 - 4*x + 2 = 0".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Asimptotlu grafik: 1/(x - 1)".to_owned()
                } else {
                    "Plot asymptote: 1/(x - 1)".to_owned()
                },
                hint: hint_plot.clone(),
                cmd: PaletteCmd::PlotExpr(SceneKind::Curve2D, "1/(x - 1)".to_owned()),
            },
            PaletteItem {
                title: self.locale.get("file.save", "Save (.mathrix)").to_owned(),
                hint: "Ctrl+S".to_owned(),
                cmd: PaletteCmd::SaveWorksheet,
            },
            PaletteItem {
                title: self.locale.get("file.open", "Open (.mathrix)").to_owned(),
                hint: "Ctrl+O".to_owned(),
                cmd: PaletteCmd::OpenWorksheet,
            },
            PaletteItem {
                title: if self.live_active {
                    self.locale
                        .get("live.disable", "Disable Live AI")
                        .to_owned()
                } else {
                    self.locale.get("live.enable", "Enable Live AI").to_owned()
                },
                hint: hint_live,
                cmd: PaletteCmd::ToggleLiveAi,
            },
            PaletteItem {
                title: if is_tr {
                    "Türev al: diff(x^3 * sin(x), x)".to_owned()
                } else {
                    "Differentiate: diff(x^3 * sin(x), x)".to_owned()
                },
                hint: hint_diff,
                cmd: PaletteCmd::RunExpr("diff(x^3 * sin(x), x)".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Kutupsal kardioid: r = 1 + cos(theta)".to_owned()
                } else {
                    "Polar cardioid: r = 1 + cos(theta)".to_owned()
                },
                hint: hint_plot,
                cmd: PaletteCmd::RunExpr("r = 1 + cos(theta)".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Köklü sadeleştirme: sqrt(8) + 2".to_owned()
                } else {
                    "Simplify radical: sqrt(8) + 2".to_owned()
                },
                hint: hint_eval.clone(),
                cmd: PaletteCmd::RunExpr("sqrt(8) + 2".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Dev kuvvet koruması: 2^(2^30)".to_owned()
                } else {
                    "Huge power guard: 2^(2^30)".to_owned()
                },
                hint: hint_eval,
                cmd: PaletteCmd::RunExpr("2^(2^30)".to_owned()),
            },
            PaletteItem {
                title: if is_tr {
                    "Dersler & Müfredat Kataloğu (34 Ders)".to_owned()
                } else {
                    "Courses & Curriculum Catalog (34 Courses)".to_owned()
                },
                hint: "Ctrl+D".to_owned(),
                cmd: PaletteCmd::OpenCourses,
            },
            PaletteItem {
                title: if is_tr {
                    "Açı modunu değiştir (Derece / Radyan)".to_owned()
                } else {
                    "Toggle Angle Mode (Deg / Rad)".to_owned()
                },
                hint: hint_mode.clone(),
                cmd: PaletteCmd::ToggleAngle,
            },
            PaletteItem {
                title: if is_tr {
                    "Sayı kümesini değiştir (ℝ Reel / ℂ Kompleks)".to_owned()
                } else {
                    "Toggle Domain (ℝ Real / ℂ Complex)".to_owned()
                },
                hint: hint_mode.clone(),
                cmd: PaletteCmd::ToggleDomain,
            },
            PaletteItem {
                title: if is_tr {
                    format!(
                        "Çıktı biçimini değiştir (Şu an: {})",
                        match self.output_format {
                            OutputFormat::Dual => "Tam + Ondalık",
                            OutputFormat::ExactOnly => "Sadece Tam",
                            OutputFormat::DecimalOnly => "Sadece Ondalık",
                        }
                    )
                } else {
                    format!(
                        "Cycle Output Format (Current: {})",
                        match self.output_format {
                            OutputFormat::Dual => "Exact + Decimal",
                            OutputFormat::ExactOnly => "Exact Only",
                            OutputFormat::DecimalOnly => "Decimal Only",
                        }
                    )
                },
                hint: hint_mode,
                cmd: PaletteCmd::CycleOutputFormat,
            },
            PaletteItem {
                title: if is_tr {
                    "Son sonucu LaTeX olarak kopyala".to_owned()
                } else {
                    "Copy last result as LaTeX".to_owned()
                },
                hint: "LaTeX".to_owned(),
                cmd: PaletteCmd::CopyLastExport(ExportFormat::Latex),
            },
            PaletteItem {
                title: if is_tr {
                    "Son sonucu Typst olarak kopyala".to_owned()
                } else {
                    "Copy last result as Typst".to_owned()
                },
                hint: "Typst".to_owned(),
                cmd: PaletteCmd::CopyLastExport(ExportFormat::Typst),
            },
            PaletteItem {
                title: if is_tr {
                    "Defteri Markdown (.md) olarak dışa aktar".to_owned()
                } else {
                    "Export worksheet as Markdown (.md)".to_owned()
                },
                hint: "Export".to_owned(),
                cmd: PaletteCmd::ExportWorksheetFile(ExportFormat::Markdown),
            },
            PaletteItem {
                title: if is_tr {
                    "Defteri HTML + MathML (.html) olarak dışa aktar".to_owned()
                } else {
                    "Export worksheet as HTML + MathML (.html)".to_owned()
                },
                hint: "Export".to_owned(),
                cmd: PaletteCmd::ExportWorksheetFile(ExportFormat::HtmlMathMl),
            },
            PaletteItem {
                title: if is_tr {
                    "Defteri 2D PNG görseli (.png) olarak dışa aktar".to_owned()
                } else {
                    "Export worksheet as 2D PNG image (.png)".to_owned()
                },
                hint: "PNG".to_owned(),
                cmd: PaletteCmd::ExportWorksheetFile(ExportFormat::Png),
            },
            PaletteItem {
                title: if is_tr {
                    "Defteri Vektör PDF (.pdf) olarak dışa aktar".to_owned()
                } else {
                    "Export worksheet as Vector PDF (.pdf)".to_owned()
                },
                hint: "PDF".to_owned(),
                cmd: PaletteCmd::ExportWorksheetFile(ExportFormat::Pdf),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Defter (Açık)".to_owned()
                } else {
                    "Theme: Notebook (Light)".to_owned()
                },
                hint: hint_theme.clone(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Defter, ThemeMode::Light)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Gece Defteri (Koyu)".to_owned()
                } else {
                    "Theme: Night Notebook (Dark)".to_owned()
                },
                hint: hint_theme.clone(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Defter, ThemeMode::Dark)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Gökyüzü (Açık)".to_owned()
                } else {
                    "Theme: Sky (Light)".to_owned()
                },
                hint: hint_theme.clone(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Gokyuzu, ThemeMode::Light)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Gece Gökyüzü (Koyu)".to_owned()
                } else {
                    "Theme: Night Sky (Dark)".to_owned()
                },
                hint: hint_theme.clone(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Gokyuzu, ThemeMode::Dark)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Prizma (Açık)".to_owned()
                } else {
                    "Theme: Prism (Light)".to_owned()
                },
                hint: hint_theme.clone(),
                cmd: PaletteCmd::SetTheme(ThemeSpec::new(ThemeId::Prizma, ThemeMode::Light)),
            },
            PaletteItem {
                title: if is_tr {
                    "Tema: Gece Prizması (Koyu)".to_owned()
                } else {
                    "Theme: Night Prism (Dark)".to_owned()
                },
                hint: hint_theme,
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
            PaletteCmd::PlotExpr(kind, expr) => {
                let cfg = PlotConfigDto {
                    kind,
                    expr,
                    ..PlotConfigDto::default()
                };
                self.open_in_graphing(&cfg, Vec::new(), cx);
            }
            PaletteCmd::OpenCourses => {
                self.toggle_courses(window, cx);
                return;
            }
            PaletteCmd::SaveWorksheet => self.save_worksheet(cx),
            PaletteCmd::OpenWorksheet => {
                let path = self
                    .current_file
                    .clone()
                    .unwrap_or_else(default_worksheet_path);
                self.open_worksheet_path(&path, cx);
            }
            PaletteCmd::CopyLastExport(fmt) => {
                let expr = self.cells.iter().rev().find_map(|cell| {
                    cell.solutions
                        .iter()
                        .rev()
                        .find_map(|s| s.result.as_ref().ok().map(|r| r.exact_code.clone()))
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            (!cell.input_canonical.is_empty()).then(|| cell.input_canonical.clone())
                        })
                });
                if let Some(code) = expr {
                    self.copy_code_as_format(&code, fmt, cx);
                } else {
                    self.status_banner = Some(if self.lang == LangDto::Tr {
                        "Dışa aktarılacak ifade henüz yok.".to_owned()
                    } else {
                        "No expression available to export yet.".to_owned()
                    });
                }
            }
            PaletteCmd::ExportWorksheetFile(fmt) => self.export_worksheet_to_file(fmt, cx),
            PaletteCmd::ToggleLiveAi => self.toggle_live_ai(cx),
            PaletteCmd::ToggleAngle => self.toggle_angle(cx),
            PaletteCmd::ToggleDomain => self.toggle_domain(cx),
            PaletteCmd::CycleOutputFormat => {
                self.output_format = self.output_format.next();
            }
            PaletteCmd::SetTheme(spec) => self.set_theme(spec, cx),
        }
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn copy_code_as_format(&mut self, code: &str, fmt: ExportFormat, cx: &mut Context<'_, Self>) {
        match export_expression(code, fmt) {
            Ok(rendered) => {
                cx.write_to_clipboard(ClipboardItem::new_string(rendered));
                let label = match fmt {
                    ExportFormat::Latex => "LaTeX",
                    ExportFormat::Typst => "Typst",
                    _ => "Export",
                };
                self.status_banner = Some(if self.lang == LangDto::Tr {
                    format!("{label} panoya kopyalandı.")
                } else {
                    format!("Copied {label} to clipboard.")
                });
            }
            Err(err) => {
                self.status_banner = Some(format!("Export error: {err}"));
            }
        }
        cx.notify();
    }

    fn export_worksheet_to_file(&mut self, fmt: ExportFormat, cx: &mut Context<'_, Self>) {
        self.sync_active_plot_config(cx);
        let doc = self.to_worksheet_doc();
        let lang = self.lang;
        let base = self
            .current_file
            .clone()
            .unwrap_or_else(default_worksheet_path);
        let target = base.with_extension(fmt.extension());
        self.status_banner = Some(if lang == LangDto::Tr {
            format!("Dışa aktarılıyor: {}…", target.display())
        } else {
            format!("Exporting: {}…", target.display())
        });
        cx.notify();

        let is_binary = matches!(
            fmt,
            ExportFormat::Png | ExportFormat::Pdf | ExportFormat::Mathrixz
        );
        cx.spawn(async move |this, cx| {
            let task_target = target.clone();
            let outcome: Result<(Option<String>, Option<String>), String> = cx
                .background_executor()
                .spawn(async move {
                    if let Some(parent) = task_target.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("Export directory creation failed: {e}"))?;
                    }
                    if is_binary {
                        let bytes = mathrix_export::export_worksheet_bytes(&doc, fmt)
                            .map_err(|e| format!("Export error: {e}"))?;
                        std::fs::write(&task_target, &bytes)
                            .map_err(|e| format!("Export file write failed: {e}"))?;
                        Ok((None, None))
                    } else {
                        let rendered = export_worksheet(&doc, fmt)
                            .map_err(|e| format!("Export error: {e}"))?;
                        let write_err = std::fs::write(&task_target, &rendered)
                            .err()
                            .map(|e| e.to_string());
                        Ok((Some(rendered), write_err))
                    }
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok((None, _)) => {
                        this.status_banner = Some(if lang == LangDto::Tr {
                            format!("Dışa aktarıldı: {}", target.display())
                        } else {
                            format!("Exported: {}", target.display())
                        });
                    }
                    Ok((Some(rendered), write_err)) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(rendered));
                        this.status_banner = Some(match write_err {
                            None => {
                                if lang == LangDto::Tr {
                                    format!(
                                        "Dışa aktarıldı ve panoya kopyalandı: {}",
                                        target.display()
                                    )
                                } else {
                                    format!("Exported & copied to clipboard: {}", target.display())
                                }
                            }
                            Some(e) => format!("Clipboard copied (file write failed: {e})"),
                        });
                    }
                    Err(msg) => {
                        this.status_banner = Some(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_top_bar(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let is_tr = self.lang == LangDto::Tr;
        let c = theme.colors;
        let search_placeholder = if is_tr {
            "Formül, komut veya çözücü ara…"
        } else {
            "Search formulas, commands, solvers…"
        };
        let worksheet_tab_label = self
            .locale
            .get(
                "topbar.view_worksheet",
                if is_tr { "Defter" } else { "Worksheet" },
            )
            .to_owned();
        let graphing_tab_label = self
            .locale
            .get(
                "topbar.view_graphing",
                if is_tr { "Grafik" } else { "Graphing" },
            )
            .to_owned();
        let solvers_tab_label = self
            .locale
            .get(
                "topbar.view_solvers",
                if is_tr { "Çözücüler" } else { "Solvers" },
            )
            .to_owned();
        let proofs_tab_label = self
            .locale
            .get(
                "topbar.view_proofs",
                if is_tr { "İspatlar" } else { "Proofs" },
            )
            .to_owned();
        let is_worksheet = self.active_page == AppPage::Worksheet;
        let is_graphing = self.active_page == AppPage::Graphing;
        let is_solvers = self.active_page == AppPage::Solvers;
        let is_proofs = self.active_page == AppPage::Proofs;
        let lang_label = match self.lang {
            LangDto::En => "EN",
            LangDto::Tr => "TR",
        };
        let theme_icon = if theme.mode.is_dark() {
            UiIcon::Moon
        } else {
            UiIcon::Sun
        };
        let theme_name = theme.localized_name(is_tr).to_owned();
        let show_update_all = self.has_stale_cells();
        let update_all_label = self
            .locale
            .get("topbar.update_all", "Update all")
            .to_owned();
        let live_active = self.live_active;
        let live_label = self
            .locale
            .get("topbar.live_ai_active", "Live AI")
            .to_owned();
        let copy_tok_label = self.locale.get("live.copy_token", "Copy token").to_owned();
        let disconnect_label = self
            .locale
            .get("topbar.live_ai_disconnect", "Disconnect")
            .to_owned();
        let is_real = self.domain == DomainDto::Real;
        let is_deg = self.angle == AngleDto::Deg;

        div()
            .h(px(54.0))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(16.0))
            .bg(to_gpui(c.card))
            .border_b_1()
            .border_color(to_gpui(c.border))
            // Left: Brand icon + MathRix wordmark + 4-tab studio switcher
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(self.render_brand_icon(26.0, false, theme))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(to_gpui(c.text))
                                    .child("MathRix"),
                            ),
                    )
                    .child(
                        div()
                            .p(px(2.0))
                            .rounded(px(9.0))
                            .bg(to_gpui(c.bg))
                            .border_1()
                            .border_color(to_gpui(c.border))
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .id("nav-page-worksheet")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.active_page = AppPage::Worksheet;
                                        this.persist_prefs(cx);
                                        let h = this.input.focus_handle(cx);
                                        window.focus(&h, cx);
                                        cx.notify();
                                    }))
                                    .child(segment_item(worksheet_tab_label, is_worksheet, &c)),
                            )
                            .child(
                                div()
                                    .id("nav-page-graphing")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.active_page = AppPage::Graphing;
                                        this.persist_prefs(cx);
                                        let h = this.graph_input.focus_handle(cx);
                                        window.focus(&h, cx);
                                        cx.notify();
                                    }))
                                    .child(segment_item(graphing_tab_label, is_graphing, &c)),
                            )
                            .child(
                                div()
                                    .id("nav-page-solvers")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_page = AppPage::Solvers;
                                        this.persist_prefs(cx);
                                        cx.notify();
                                    }))
                                    .child(segment_item(solvers_tab_label, is_solvers, &c)),
                            )
                            .child(
                                div()
                                    .id("nav-page-proofs")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_page = AppPage::Proofs;
                                        this.persist_prefs(cx);
                                        cx.notify();
                                    }))
                                    .child(segment_item(proofs_tab_label, is_proofs, &c)),
                            ),
                    )
                    .when(is_worksheet, |row| {
                        let keypad_open = self.keypad_open;
                        let keypad_lbl = if is_tr { "Klavye" } else { "Keypad" };
                        row.child(
                            div()
                                .id("btn-toggle-keypad")
                                .cursor_pointer()
                                .h(px(30.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .bg(to_gpui(if keypad_open {
                                    theme.math.exact_badge
                                } else {
                                    c.bg
                                }))
                                .border_1()
                                .border_color(to_gpui(if keypad_open {
                                    c.primary.with_alpha(0.38)
                                } else {
                                    c.border
                                }))
                                .hover(move |s| s.border_color(to_gpui(c.primary.with_alpha(0.45))))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(to_gpui(if keypad_open {
                                    theme.math.exact
                                } else {
                                    c.text
                                }))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.keypad_open = !this.keypad_open;
                                    let h = this.input.focus_handle(cx);
                                    window.focus(&h, cx);
                                    cx.notify();
                                }))
                                .child(ui_icon(
                                    UiIcon::Keyboard,
                                    14.0,
                                    to_gpui(if keypad_open {
                                        theme.math.exact
                                    } else {
                                        c.muted
                                    }),
                                ))
                                .child(keypad_lbl),
                        )
                    }),
            )
            // Center: Spacious, prominent Search / Command bar (Ctrl+K)
            .child(
                div()
                    .id("topbar-cmd-palette")
                    .cursor_pointer()
                    .flex_1()
                    .min_w(px(170.0))
                    .max_w(px(380.0))
                    .h(px(34.0))
                    .px(px(12.0))
                    .rounded(px(10.0))
                    .bg(to_gpui(c.bg))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .hover(move |s| s.border_color(to_gpui(c.primary.with_alpha(0.45))))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(ui_icon(UiIcon::Search, 14.0, to_gpui(c.muted))),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(to_gpui(c.muted))
                                    .child(search_placeholder),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .bg(to_gpui(c.card))
                            .border_1()
                            .border_color(to_gpui(c.border))
                            .text_size(px(10.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(to_gpui(c.muted))
                            .child("Ctrl+K"),
                    ),
            )
            // Right: Tidy, non-scattered control group
            .child(
                div()
                    .flex_shrink_0()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .when(live_active, |row| {
                        let scope_read = self.live_scope_read;
                        let scope_append = self.live_scope_append;
                        let scope_plot = self.live_scope_plot;
                        let (lbl_r, lbl_a, lbl_p) = if is_tr {
                            ("Oku", "Ekle", "Grafik")
                        } else {
                            ("Read", "Append", "Plot")
                        };
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded_full()
                                .bg(to_gpui(theme.math.exact_badge))
                                .border_1()
                                .border_color(to_gpui(c.primary.with_alpha(0.25)))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(to_gpui(theme.math.exact))
                                        .child(format!("● {live_label}")),
                                )
                                .child(
                                    div()
                                        .id("btn-live-scope-read")
                                        .cursor_pointer()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(5.0))
                                        .bg(to_gpui(if scope_read {
                                            c.chip_primary_bg
                                        } else {
                                            c.card
                                        }))
                                        .text_size(px(10.0))
                                        .text_color(to_gpui(if scope_read {
                                            c.chip_primary_text
                                        } else {
                                            c.muted
                                        }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_live_scope(LiveScope::ReadWorksheet, cx);
                                        }))
                                        .child(lbl_r),
                                )
                                .child(
                                    div()
                                        .id("btn-live-scope-append")
                                        .cursor_pointer()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(5.0))
                                        .bg(to_gpui(if scope_append {
                                            c.chip_primary_bg
                                        } else {
                                            c.card
                                        }))
                                        .text_size(px(10.0))
                                        .text_color(to_gpui(if scope_append {
                                            c.chip_primary_text
                                        } else {
                                            c.muted
                                        }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_live_scope(LiveScope::AppendCell, cx);
                                        }))
                                        .child(lbl_a),
                                )
                                .child(
                                    div()
                                        .id("btn-live-scope-plot")
                                        .cursor_pointer()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(5.0))
                                        .bg(to_gpui(if scope_plot {
                                            c.chip_primary_bg
                                        } else {
                                            c.card
                                        }))
                                        .text_size(px(10.0))
                                        .text_color(to_gpui(if scope_plot {
                                            c.chip_primary_text
                                        } else {
                                            c.muted
                                        }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_live_scope(LiveScope::RenderPlotScene, cx);
                                        }))
                                        .child(lbl_p),
                                )
                                .child(
                                    div()
                                        .id("btn-live-copy")
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(6.0))
                                        .bg(to_gpui(c.card))
                                        .text_size(px(10.0))
                                        .text_color(to_gpui(c.text))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.copy_live_token(cx);
                                        }))
                                        .child(copy_tok_label),
                                )
                                .child(
                                    div()
                                        .id("btn-live-disconnect")
                                        .cursor_pointer()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(6.0))
                                        .bg(to_gpui(c.card))
                                        .text_size(px(10.0))
                                        .text_color(to_gpui(c.secondary_text))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.disconnect_live_ai(cx);
                                        }))
                                        .child(disconnect_label),
                                ),
                        )
                    })
                    .when(show_update_all, |row| {
                        row.child(
                            div()
                                .id("btn-update-all")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .bg(to_gpui(c.chip_primary_bg))
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(to_gpui(c.chip_primary_text))
                                .on_click(cx.listener(|this, _, _, cx| this.update_all_stale(cx)))
                                .child(update_all_label),
                        )
                    })
                    // ONE consolidated mode pill: ℝ|ℂ  |  Deg|Rad
                    .child(
                        div()
                            .p(px(2.0))
                            .rounded(px(9.0))
                            .bg(to_gpui(c.bg))
                            .border_1()
                            .border_color(to_gpui(c.border))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .id("btn-domain")
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_domain(cx)))
                                    .child(math_segment_item("\u{211D}", is_real, &c))
                                    .child(math_segment_item("\u{2102}", !is_real, &c)),
                            )
                            .child(div().w(px(1.0)).h(px(16.0)).bg(to_gpui(c.border)))
                            .child(
                                div()
                                    .id("btn-angle")
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_angle(cx)))
                                    .child(segment_item("Deg", is_deg, &c))
                                    .child(segment_item("Rad", !is_deg, &c)),
                            ),
                    )
                    // Compact language + theme pills (no cramped right plot drawer toggle!)
                    .child(top_pill("btn-lang", lang_label.to_owned(), &c).on_click(
                        cx.listener(|this, _, _, cx| this.toggle_language(cx)),
                    ))
                    .child(
                        div()
                            .id("btn-theme")
                            .cursor_pointer()
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .bg(to_gpui(c.bg))
                            .border_1()
                            .border_color(to_gpui(c.border))
                            .hover(move |s| s.border_color(to_gpui(c.primary.with_alpha(0.4))))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(to_gpui(c.text))
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_theme(cx)))
                            .child(ui_icon(theme_icon, 13.5, to_gpui(c.muted)))
                            .child(theme_name),
                    ),
            )
    }

    fn render_brand_icon(&self, size_px: f32, elevated: bool, theme: &Theme) -> gpui::Div {
        let icon = img(Arc::clone(&self.brand_icon))
            .w(px(size_px))
            .h(px(size_px));
        if elevated {
            div()
                .flex_shrink_0()
                .w(px(size_px))
                .h(px(size_px))
                .rounded(px((size_px * 0.24).round()))
                .shadow(card_shadow(theme))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(icon)
        } else {
            div()
                .flex_shrink_0()
                .w(px(size_px))
                .h(px(size_px))
                .flex()
                .items_center()
                .justify_center()
                .child(icon)
        }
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
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .w_full()
            .py(px(40.0))
            .px(px(24.0))
            .gap(px(12.0))
            .child(self.render_brand_icon(68.0, true, theme))
            .child(
                div()
                    .mt(px(6.0))
                    .text_size(px(26.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(to_gpui(c.text))
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(560.0))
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
                    .justify_center()
                    .gap(px(12.0))
                    .children(
                        starters
                            .into_iter()
                            .enumerate()
                            .map(|(idx, (expr, desc, tag))| {
                                let expr_owned = expr.to_owned();
                                let starter_box = self.math_cache.borrow_mut().layout_code(
                                    expr,
                                    &ParseConfig::default(),
                                    18.5,
                                    ColorRole::Ink,
                                );
                                div()
                                    .id(("starter-card", idx))
                                    .cursor_pointer()
                                    .w(px(356.0))
                                    .p(px(18.0))
                                    .rounded(px(theme.radii.card))
                                    .bg(to_gpui(c.card))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .hover(move |s| {
                                        s.border_color(to_gpui(c.primary.with_alpha(0.45)))
                                    })
                                    .shadow(card_shadow(theme))
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.submit_expression(&expr_owned, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(match starter_box {
                                                Some(boxed) => div()
                                                    .min_w(px(0.0))
                                                    .overflow_hidden()
                                                    .child(render_math_box(boxed, theme)),
                                                None => div()
                                                    .font_family(CODE_FONT_FAMILY)
                                                    .text_size(px(15.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(to_gpui(c.text))
                                                    .child(expr),
                                            })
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
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(to_gpui(c.muted))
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
        let cached_label = self
            .locale
            .get("cell.cached_badge", "From cache")
            .to_owned();
        let ai_badge_label = self.locale.get("cell.ai_badge", "AI").to_owned();
        let compute_complex_label = self
            .locale
            .get("warnings.compute_in_complex", "Compute in ℂ")
            .to_owned();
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

        // Render Markdown Note cells calmly without math smart chips or worker execution.
        if cell.kind == CellKindDto::Note {
            let note_text = cell
                .note_markdown
                .clone()
                .unwrap_or_else(|| cell.input_raw.clone());
            return div()
                .w_full()
                .max_w(px(760.0))
                .flex_shrink_0()
                .px(px(20.0))
                .py(px(14.0))
                .rounded(px(theme.radii.card))
                .bg(to_gpui(c.step_bg))
                .border_1()
                .border_color(to_gpui(c.border))
                .text_size(px(14.0))
                .text_color(to_gpui(c.text))
                .child(note_text);
        }

        let is_tr = self.lang == LangDto::Tr;
        let kind_label = input_kind_label(cell.classification.kind, is_tr);
        let is_last_cell = self.cells.last().is_some_and(|last| last.id == cell_id);
        let computing_worker_label = self
            .locale
            .get("cell.computing_worker", "Computing in isolated worker…")
            .to_owned();
        let digits_tpl = self
            .locale
            .get("cell.digits_collapsed", "{digits} digits")
            .to_owned();
        let extraneous_tpl = self
            .locale
            .get("solve.extraneous_rejected", "Extraneous rejected: {roots}")
            .to_owned();
        let no_real_sol_label = self
            .locale
            .get("solve.no_real_solution", "No real solution")
            .to_owned();
        let assuming_prefix = if is_tr { "varsayım: " } else { "assuming: " };
        let has_lower_section = is_running_progress
            || is_cancelled
            || !cell.solutions.is_empty()
            || cell.inline_plot.is_some();

        // ONE unified, modern elevated card per calculation (zero colliding borders, strict flex_shrink_0)
        div()
            .w_full()
            .max_w(px(760.0))
            .flex_shrink_0()
            .rounded(px(theme.radii.card))
            .bg(to_gpui(c.card))
            .border_1()
            .border_color(to_gpui(c.border))
            .shadow(card_shadow(theme))
            .overflow_hidden()
            .flex()
            .flex_col()
            // Top section: quiet metadata + prominent code expression + contextual smart chips
            .child(
                div()
                    .w_full()
                    .px(px(20.0))
                    .py(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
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
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(to_gpui(c.muted))
                                            .child(format!("#{cell_id} · {kind_label}")),
                                    )
                                    .when(cell.ai_authored, |row| {
                                        row.child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(to_gpui(m.exact_badge))
                                                .text_size(px(10.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(to_gpui(m.exact))
                                                .child(ai_badge_label.clone()),
                                        )
                                    }),
                            )
                            .when(cell.stale, |row| {
                                row.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(to_gpui(c.bg))
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(to_gpui(c.secondary_text))
                                        .child(stale_label),
                                )
                            }),
                    )
                    // Preserved immutable user expression rendered as real 2D math (with clean code fallback)
                    .child({
                        let input_box = if cell.input_canonical.len() <= 240 {
                            self.math_cache.borrow_mut().layout_code(
                                &cell.input_canonical,
                                &ParseConfig::default(),
                                21.0,
                                ColorRole::Ink,
                            )
                        } else {
                            None
                        };
                        match input_box {
                            Some(boxed) => div()
                                .id(SharedString::from(format!("cell-in-scroll-{cell_id}")))
                                .w_full()
                                .overflow_x_scroll()
                                .py(px(2.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(render_math_box(boxed, theme)),
                                ),
                            None => div()
                                .id(SharedString::from(format!("cell-in-text-{cell_id}")))
                                .w_full()
                                .max_h(px(160.0))
                                .overflow_y_scroll()
                                .child(
                                    div()
                                        .w_full()
                                        .flex_shrink_0()
                                        .font_family(CODE_FONT_FAMILY)
                                        .text_size(px(15.5))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(to_gpui(c.text))
                                        .child(wrap_long_unbroken_tokens(&cell.input_raw, 72)),
                                ),
                        }
                    })
                    // Contextual smart chips: 1 primary + <=3 secondary + More (single hairline border)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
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
                                        .px(px(12.0))
                                        .py(px(5.0))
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
                                        .child(render_inline_math_label(&label, 13.0))
                                },
                            ))
                            .when(has_overflow, |row| {
                                row.child(
                                    div()
                                        .id(SharedString::from(format!("more-{cell_id}")))
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded_full()
                                        .bg(to_gpui(c.bg))
                                        .border_1()
                                        .border_color(to_gpui(c.border))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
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
                                        .child(ui_icon(UiIcon::More, 13.0, to_gpui(c.muted)))
                                        .child(more_label),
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
                                        .px(px(11.0))
                                        .py(px(5.0))
                                        .rounded_full()
                                        .bg(to_gpui(c.chip_bg))
                                        .border_1()
                                        .border_color(to_gpui(c.chip_border))
                                        .text_size(px(12.0))
                                        .text_color(to_gpui(c.chip_text))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.dispatch_cell_action(cell_id, &action, cx);
                                        }))
                                        .child(render_inline_math_label(&label, 13.0))
                                },
                            )),
                    ),
            )
            // Internal hairline separator between input and results/status
            .when(has_lower_section, |card| {
                card.child(div().w_full().h(px(1.0)).bg(to_gpui(c.border)))
            })
            // 150 ms delayed progress strip + real Cancel button (inside unified card)
            .when(is_running_progress, |col| {
                col.child(
                    div()
                        .w_full()
                        .px(px(20.0))
                        .py(px(12.0))
                        .bg(to_gpui(c.step_bg))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(to_gpui(c.muted))
                                .child(computing_worker_label),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("cancel-{cell_id}")))
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .bg(to_gpui(c.card))
                                .border_1()
                                .border_color(to_gpui(c.border))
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
            // Cancelled banner (input preserved untouched)
            .when(is_cancelled, |col| {
                col.child(
                    div()
                        .w_full()
                        .px(px(20.0))
                        .py(px(10.0))
                        .bg(to_gpui(c.step_bg))
                        .text_size(px(12.0))
                        .text_color(to_gpui(c.muted))
                        .child(cancelled_msg),
                )
            })
            // Unified Solution Sections separated by hairline dividers with clean 3 px accent bar
            .children(cell.solutions.iter().enumerate().map(|(sol_idx, sol)| {
                let exact_badge = exact_badge_label.clone();
                let show_steps = show_steps_label.clone();
                let hide_steps = hide_steps_label.clone();
                let deg_warn = deg_warn_text.clone();
                let switch_rad = switch_rad_label.clone();
                let cached_badge = cached_label.clone();
                let complex_btn_label = compute_complex_label.clone();
                let needs_top_divider = sol_idx > 0 || is_running_progress || is_cancelled;

                // Show quiet mode tag when past solution ran in a different mode or in ℂ
                let show_mode_tag = sol.domain != self.domain
                    || sol.angle != self.angle
                    || sol.domain == DomainDto::Complex;
                let mode_domain_glyph = match sol.domain {
                    DomainDto::Real => "\u{211D}",
                    DomainDto::Complex => "\u{2102}",
                };
                let mode_angle_label = match sol.angle {
                    AngleDto::Deg => "Deg",
                    AngleDto::Rad => "Rad",
                };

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
                        let assumptions_text = if dto.assumptions.is_empty() {
                            None
                        } else {
                            Some(format!("{assuming_prefix}{}", dto.assumptions.join(", ")))
                        };
                        let from_cache = sol.from_cache;
                        let solve_info = dto.solve.clone();
                        let complex_hint = solve_info.as_ref().is_some_and(|s| s.complex_hint);
                        let extraneous_list = solve_info
                            .as_ref()
                            .map(|s| s.extraneous_code.clone())
                            .unwrap_or_default();

                        let digits_tpl_card = digits_tpl.clone();
                        let extraneous_tpl_card = extraneous_tpl.clone();
                        let no_real_sol_card = no_real_sol_label.clone();

                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .when(needs_top_divider, |sec| {
                                sec.child(div().w_full().h(px(1.0)).bg(to_gpui(c.border)))
                            })
                            .child(
                                div()
                                    .w_full()
                                    .px(px(20.0))
                                    .py(px(16.0))
                                    .flex()
                                    .flex_row()
                                    .gap(px(14.0))
                                    // Calm neutral vertical accent bar inside result block (zero blue math chrome)
                                    .child(
                                        div()
                                            .w(px(3.0))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(to_gpui(c.muted.with_alpha(0.32))),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.0))
                                            // Quiet metadata row: Exact pill · action · mode tag · cache · LaTeX/Typst · ms
                                            .child({
                                                let copy_src = if dto.exact_code.is_empty() {
                                                    cell.input_canonical.clone()
                                                } else {
                                                    dto.exact_code.clone()
                                                };
                                                let copy_tex = copy_src.clone();
                                                let copy_typ = copy_src;
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .items_center()
                                                            .gap(px(8.0))
                                                            .child(
                                                                div()
                                                                    .px(px(8.0))
                                                                    .py(px(2.0))
                                                                    .rounded_full()
                                                                    .bg(to_gpui(c.bg))
                                                                    .border_1()
                                                                    .border_color(to_gpui(c.border))
                                                                    .text_size(px(11.0))
                                                                    .font_weight(
                                                                        gpui::FontWeight::MEDIUM,
                                                                    )
                                                                    .text_color(to_gpui(c.text))
                                                                    .child(exact_badge),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.0))
                                                                    .font_weight(
                                                                        gpui::FontWeight::MEDIUM,
                                                                    )
                                                                    .text_color(to_gpui(c.muted))
                                                                    .child(
                                                                        sol.action_label.clone(),
                                                                    ),
                                                            )
                                                            .when(show_mode_tag, |row| {
                                                                row.child(
                                                                    div()
                                                                        .px(px(7.0))
                                                                        .py(px(2.0))
                                                                        .rounded_full()
                                                                        .bg(to_gpui(c.bg))
                                                                        .border_1()
                                                                        .border_color(to_gpui(
                                                                            c.border,
                                                                        ))
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(3.0))
                                                                        .text_size(px(10.0))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(to_gpui(
                                                                            c.muted,
                                                                        ))
                                                                        .child(
                                                                            div()
                                                                                .font_family(
                                                                                    MATH_FONT_FAMILY,
                                                                                )
                                                                                .text_size(px(11.5))
                                                                                .line_height(px(
                                                                                    12.0,
                                                                                ))
                                                                                .child(
                                                                                    mode_domain_glyph,
                                                                                ),
                                                                        )
                                                                        .child(format!(
                                                                            "· {mode_angle_label}"
                                                                        )),
                                                                )
                                                            })
                                                            .when(from_cache, |row| {
                                                                row.child(
                                                                    div()
                                                                        .px(px(7.0))
                                                                        .py(px(1.0))
                                                                        .rounded_full()
                                                                        .bg(to_gpui(c.bg))
                                                                        .text_size(px(10.0))
                                                                        .text_color(to_gpui(
                                                                            c.muted,
                                                                        ))
                                                                        .child(cached_badge),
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
                                                                    .id(SharedString::from(format!(
                                                                        "copy-tex-{cell_id}-{sol_idx}"
                                                                    )))
                                                                    .cursor_pointer()
                                                                    .px(px(6.0))
                                                                    .py(px(1.0))
                                                                    .rounded(px(5.0))
                                                                    .bg(to_gpui(c.bg))
                                                                    .border_1()
                                                                    .border_color(to_gpui(c.border))
                                                                    .text_size(px(10.0))
                                                                    .text_color(to_gpui(c.muted))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.copy_code_as_format(
                                                                                &copy_tex,
                                                                                ExportFormat::Latex,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child("LaTeX"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id(SharedString::from(format!(
                                                                        "copy-typ-{cell_id}-{sol_idx}"
                                                                    )))
                                                                    .cursor_pointer()
                                                                    .px(px(6.0))
                                                                    .py(px(1.0))
                                                                    .rounded(px(5.0))
                                                                    .bg(to_gpui(c.bg))
                                                                    .border_1()
                                                                    .border_color(to_gpui(c.border))
                                                                    .text_size(px(10.0))
                                                                    .text_color(to_gpui(c.muted))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.copy_code_as_format(
                                                                                &copy_typ,
                                                                                ExportFormat::Typst,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child("Typst"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.0))
                                                                    .text_color(to_gpui(c.muted))
                                                                    .child(format!(
                                                                        "{:.1} ms",
                                                                        dto.meta.timing_ms
                                                                    )),
                                                            ),
                                                    )
                                            })
                                            // Primary Exact Result in real 2D MathView (stacked fractions, 2D radicals,
                                            // superscripts, and labeled solve roots `x₁ = ...`, `x₂ = ...`)
                                            .when(show_exact_line, |card| {
                                                let canon_cfg = ParseConfig::default();
                                                // If Solve produced finite roots, lay out each root as a crisp 2D equation pair!
                                                let solve_root_boxes: Vec<_> = solve_info
                                                    .as_ref()
                                                    .filter(|s| {
                                                        s.kind == SolutionSetKindDto::Finite
                                                            && !s.solutions_code.is_empty()
                                                    })
                                                    .map(|s| {
                                                        let var_name = match &cell.last_action {
                                                            Some(ChipAction::Solve { var })
                                                                if !var.is_empty() =>
                                                            {
                                                                var.as_str()
                                                            }
                                                            _ => "x",
                                                        };
                                                        let multi = s.solutions_code.len() > 1;
                                                        let mut cache =
                                                            self.math_cache.borrow_mut();
                                                        s.solutions_code
                                                            .iter()
                                                            .enumerate()
                                                            .filter_map(|(i, code)| {
                                                                if code.len() > 240 {
                                                                    return None;
                                                                }
                                                                let lhs = if multi {
                                                                    format!("{var_name}_{}", i + 1)
                                                                } else {
                                                                    var_name.to_owned()
                                                                };
                                                                cache.layout_equation_pair(
                                                                    &lhs,
                                                                    code,
                                                                    &canon_cfg,
                                                                    24.0,
                                                                    ColorRole::Ink,
                                                                )
                                                            })
                                                            .collect()
                                                    })
                                                    .unwrap_or_default();

                                                if solve_root_boxes.is_empty() {
                                                    let exact_box = if !dto.exact_code.is_empty()
                                                        && dto.exact_code.len() <= 240
                                                    {
                                                        self.math_cache.borrow_mut().layout_code(
                                                            &dto.exact_code,
                                                            &canon_cfg,
                                                            26.0,
                                                            ColorRole::Ink,
                                                        )
                                                    } else {
                                                        None
                                                    };
                                                    match exact_box {
                                                        Some(boxed) => card.child(
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "sol-exact-scroll-{cell_id}-{sol_idx}"
                                                                )))
                                                                .pt(px(2.0))
                                                                .pb(px(4.0))
                                                                .w_full()
                                                                .overflow_x_scroll()
                                                                .child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .child(render_math_box(
                                                                            boxed, theme,
                                                                        )),
                                                                ),
                                                        ),
                                                        None if shown_exact.len() > 120
                                                            || shown_exact.contains('\n') =>
                                                        {
                                                            card.child(
                                                                div()
                                                                    .id(SharedString::from(format!(
                                                                        "sol-text-scroll-{cell_id}-{sol_idx}"
                                                                    )))
                                                                    .mt(px(2.0))
                                                                    .w_full()
                                                                    .max_h(px(320.0))
                                                                    .overflow_y_scroll()
                                                                    .rounded(px(8.0))
                                                                    .bg(to_gpui(c.step_bg))
                                                                    .border_1()
                                                                    .border_color(to_gpui(c.border))
                                                                    .child(
                                                                        div()
                                                                            .w_full()
                                                                            .flex_shrink_0()
                                                                            .p(px(10.0))
                                                                            .font_family(
                                                                                CODE_FONT_FAMILY,
                                                                            )
                                                                            .text_size(px(13.5))
                                                                            .text_color(to_gpui(
                                                                                c.text,
                                                                            ))
                                                                            .child(
                                                                                wrap_long_unbroken_tokens(
                                                                                    &shown_exact,
                                                                                    72,
                                                                                ),
                                                                            ),
                                                                    ),
                                                            )
                                                        }
                                                        None => card.child(
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "sol-short-scroll-{cell_id}-{sol_idx}"
                                                                )))
                                                                .pt(px(2.0))
                                                                .pb(px(4.0))
                                                                .w_full()
                                                                .overflow_x_scroll()
                                                                .child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .font_family(
                                                                            MATH_FONT_FAMILY,
                                                                        )
                                                                        .text_size(px(24.0))
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(to_gpui(c.text))
                                                                        .child(shown_exact),
                                                                ),
                                                        ),
                                                    }
                                                } else {
                                                    card.child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "sol-roots-scroll-{cell_id}-{sol_idx}"
                                                            )))
                                                            .pt(px(2.0))
                                                            .pb(px(4.0))
                                                            .w_full()
                                                            .overflow_x_scroll()
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .flex()
                                                                    .flex_wrap()
                                                                    .items_center()
                                                                    .gap(px(22.0))
                                                                    .children(
                                                                        solve_root_boxes
                                                                            .into_iter()
                                                                            .map(|boxed| {
                                                                                div()
                                                                                    .flex_shrink_0()
                                                                                    .child(
                                                                                        render_math_box(
                                                                                            boxed,
                                                                                            theme,
                                                                                        ),
                                                                                    )
                                                                            }),
                                                                    ),
                                                            ),
                                                    )
                                                }
                                            })
                                            // Guaranteed Decimal Approximation (never double-prefix `≈`, horizontally scrollable)
                                            .when_some(
                                                if show_dec_line { dec_val } else { None },
                                                |card, dec| {
                                                    let display_dec = if dec.contains('≈') {
                                                        dec
                                                    } else {
                                                        format!("≈ {dec}")
                                                    };
                                                    card.child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "sol-dec-scroll-{cell_id}-{sol_idx}"
                                                            )))
                                                            .w_full()
                                                            .overflow_x_scroll()
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .whitespace_nowrap()
                                                                    .font_family(MATH_FONT_FAMILY)
                                                                    .text_size(px(14.5))
                                                                    .text_color(to_gpui(c.muted))
                                                                    .child(display_dec),
                                                            ),
                                                    )
                                                },
                                            )
                                            // Subtle `assuming:` badge when symbolic domain assumptions apply
                                            .when_some(assumptions_text, |card, text| {
                                                card.child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .px(px(8.0))
                                                                .py(px(2.0))
                                                                .rounded_full()
                                                                .bg(to_gpui(c.step_bg))
                                                                .text_size(px(11.0))
                                                                .text_color(to_gpui(c.muted))
                                                                .child(text),
                                                        ),
                                                )
                                            })
                                            // Unmaterialized Huge Power SizeEstimate Card (e.g. 2^(2^30))
                                            .when_some(size_est, |card, est| {
                                                let digits_lbl = digits_tpl_card.replace(
                                                    "{digits}",
                                                    &format_grouped_u64(est.digits),
                                                );
                                                card.child(
                                                    div()
                                                        .mt(px(2.0))
                                                        .px(px(12.0))
                                                        .py(px(8.0))
                                                        .rounded(px(8.0))
                                                        .bg(to_gpui(c.step_bg))
                                                        .font_family(CODE_FONT_FAMILY)
                                                        .text_size(px(13.0))
                                                        .text_color(to_gpui(m.approx))
                                                        .child(format!(
                                                            "{digits_lbl} · {}… × 10^{}",
                                                            est.leading, est.exp10
                                                        )),
                                                )
                                            })
                                            // Calm extraneous-root note when solver rejected invalid candidate roots
                                            .when(!extraneous_list.is_empty(), |card| {
                                                card.child(
                                                    div()
                                                        .px(px(10.0))
                                                        .py(px(6.0))
                                                        .rounded(px(8.0))
                                                        .bg(to_gpui(c.step_bg))
                                                        .text_size(px(12.0))
                                                        .text_color(to_gpui(c.muted))
                                                        .child(extraneous_tpl_card.replace(
                                                            "{roots}",
                                                            &extraneous_list.join(", "),
                                                        )),
                                                )
                                            })
                                            // Calm `Compute in ℂ` hint chip when Δ < 0 in Real domain
                                            .when(complex_hint, |card| {
                                                card.child(
                                                    div()
                                                        .mt(px(2.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(10.0))
                                                        .px(px(12.0))
                                                        .py(px(8.0))
                                                        .rounded(px(8.0))
                                                        .bg(to_gpui(c.step_bg))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .text_color(to_gpui(
                                                                    c.secondary_text,
                                                                ))
                                                                .child(no_real_sol_card),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "complex-hint-{cell_id}-{sol_idx}"
                                                                )))
                                                                .cursor_pointer()
                                                                .flex_shrink_0()
                                                                .px(px(11.0))
                                                                .py(px(4.0))
                                                                .rounded_full()
                                                                .bg(to_gpui(c.chip_primary_bg))
                                                                .text_size(px(11.0))
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .text_color(to_gpui(
                                                                    c.chip_primary_text,
                                                                ))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.dispatch_cell_action(
                                                                            cell_id,
                                                                            &ChipAction::ComputeInComplex,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(render_inline_math_label(
                                                                    &complex_btn_label,
                                                                    12.5,
                                                                )),
                                                        ),
                                                )
                                            })
                                            // Calm one-line Degree-mode calculus warning + Switch to Radians chip
                                            .when(deg_hint, |card| {
                                                card.child(
                                                    div()
                                                        .mt(px(2.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(10.0))
                                                        .px(px(12.0))
                                                        .py(px(8.0))
                                                        .rounded(px(8.0))
                                                        .bg(to_gpui(c.step_bg))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .text_color(to_gpui(
                                                                    c.secondary_text,
                                                                ))
                                                                .child(deg_warn),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "rad-hint-{cell_id}-{sol_idx}"
                                                                )))
                                                                .cursor_pointer()
                                                                .flex_shrink_0()
                                                                .px(px(11.0))
                                                                .py(px(4.0))
                                                                .rounded_full()
                                                                .bg(to_gpui(c.chip_primary_bg))
                                                                .text_size(px(11.0))
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .text_color(to_gpui(
                                                                    c.chip_primary_text,
                                                                ))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.switch_to_radians_and_rerun(
                                                                            cell_id, cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(switch_rad),
                                                        ),
                                                )
                                            })
                                            // Expandable Step-by-Step Pedagogical Drawer (EN / TR)
                                            .when(step_count > 0, |card| {
                                                card.child(
                                                    div()
                                                        .pt(px(4.0))
                                                        .id(SharedString::from(format!(
                                                            "steps-btn-{cell_id}-{sol_idx}"
                                                        )))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(5.0))
                                                        .text_size(px(12.0))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(to_gpui(c.primary))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                let mut expanded_now = false;
                                                                if let Some(target) = this
                                                                    .cells
                                                                    .iter_mut()
                                                                    .find(|x| x.id == cell_id)
                                                                    && let Some(s) = target
                                                                        .solutions
                                                                        .get_mut(sol_idx)
                                                                {
                                                                    s.steps_expanded =
                                                                        !s.steps_expanded;
                                                                    expanded_now = s.steps_expanded;
                                                                    cx.notify();
                                                                }
                                                                if expanded_now && is_last_cell {
                                                                    this.scroll_to_bottom(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child(if steps_expanded {
                                                            hide_steps
                                                        } else {
                                                            format!("{show_steps} ({step_count})")
                                                        })
                                                        .child(ui_icon(
                                                            if steps_expanded {
                                                                UiIcon::ChevronUp
                                                            } else {
                                                                UiIcon::ChevronDown
                                                            },
                                                            13.0,
                                                            to_gpui(c.primary),
                                                        )),
                                                )
                                            })
                                            .when(
                                                steps_expanded && !steps_clone.is_empty(),
                                                |card| {
                                                    card.child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "sol-steps-scroll-{cell_id}-{sol_idx}"
                                                            )))
                                                            .mt(px(4.0))
                                                            .w_full()
                                                            .max_h(px(360.0))
                                                            .overflow_y_scroll()
                                                            .rounded(px(10.0))
                                                            .bg(to_gpui(c.step_bg))
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .flex_shrink_0()
                                                                    .p(px(14.0))
                                                                    .flex()
                                                                    .flex_col()
                                                                    .gap(px(10.0))
                                                                    .children(
                                                                        steps_clone
                                                                            .into_iter()
                                                                            .enumerate()
                                                                            .map(|(i, st)| {
                                                                                let canon_cfg =
                                                                                    ParseConfig::default();
                                                                                let (before_box, after_box) = {
                                                                                    let mut cache = self
                                                                                        .math_cache
                                                                                        .borrow_mut();
                                                                                    let b = if st.before.len()
                                                                                        <= 180
                                                                                    {
                                                                                        cache.layout_code(
                                                                                            &st.before,
                                                                                            &canon_cfg,
                                                                                            16.5,
                                                                                            ColorRole::Ink,
                                                                                        )
                                                                                    } else {
                                                                                        None
                                                                                    };
                                                                                    let a = if st.after.len()
                                                                                        <= 180
                                                                                    {
                                                                                        cache.layout_code(
                                                                                            &st.after,
                                                                                            &canon_cfg,
                                                                                            16.5,
                                                                                            ColorRole::Ink,
                                                                                        )
                                                                                    } else {
                                                                                        None
                                                                                    };
                                                                                    (b, a)
                                                                                };
                                                                                div()
                                                                                    .flex_shrink_0()
                                                                                    .w_full()
                                                                                    .flex()
                                                                                    .flex_col()
                                                                                    .gap(px(4.0))
                                                                                    .child(
                                                                                        div()
                                                                                            .id(SharedString::from(format!(
                                                                                                "step-row-{cell_id}-{sol_idx}-{i}"
                                                                                            )))
                                                                                            .w_full()
                                                                                            .overflow_x_scroll()
                                                                                            .child(
                                                                                                div()
                                                                                                    .flex_shrink_0()
                                                                                                    .flex()
                                                                                                    .items_center()
                                                                                                    .gap(px(8.0))
                                                                                                    .child(
                                                                                                        div()
                                                                                                            .flex_shrink_0()
                                                                                                            .text_size(px(12.0))
                                                                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                                                            .text_color(to_gpui(c.muted))
                                                                                                            .child(format!("{}.", i + 1)),
                                                                                                    )
                                                                                                    .child(match before_box {
                                                                                                        Some(boxed) => div()
                                                                                                            .flex_shrink_0()
                                                                                                            .child(render_math_box(boxed, theme)),
                                                                                                        None => div()
                                                                                                            .flex_shrink_0()
                                                                                                            .font_family(MATH_FONT_FAMILY)
                                                                                                            .text_size(px(13.0))
                                                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                                                            .text_color(to_gpui(c.text))
                                                                                                            .child(st.before),
                                                                                                    })
                                                                                                    .child(
                                                                                                        div()
                                                                                                            .flex_shrink_0()
                                                                                                            .text_size(px(13.0))
                                                                                                            .text_color(to_gpui(c.muted))
                                                                                                            .child("→"),
                                                                                                    )
                                                                                                    .child(match after_box {
                                                                                                        Some(boxed) => div()
                                                                                                            .flex_shrink_0()
                                                                                                            .child(render_math_box(boxed, theme)),
                                                                                                        None => div()
                                                                                                            .flex_shrink_0()
                                                                                                            .font_family(MATH_FONT_FAMILY)
                                                                                                            .text_size(px(13.0))
                                                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                                                            .text_color(to_gpui(c.text))
                                                                                                            .child(st.after),
                                                                                                    }),
                                                                                            ),
                                                                                    )
                                                                                    .child(
                                                                                        div()
                                                                                            .pl(px(18.0))
                                                                                            .text_size(px(
                                                                                                11.5,
                                                                                            ))
                                                                                            .text_color(
                                                                                                to_gpui(
                                                                                                    c.muted,
                                                                                                ),
                                                                                            )
                                                                                            .child(st.why),
                                                                                    )
                                                                            }),
                                                                    ),
                                                            ),
                                                    )
                                                },
                                            ),
                                    ),
                            )
                    }
                    Err(err) => {
                        let kind_label = self.error_kind_label(err.kind);
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .when(needs_top_divider, |sec| {
                                sec.child(div().w_full().h(px(1.0)).bg(to_gpui(c.border)))
                            })
                            .child(
                                div()
                                    .w_full()
                                    .px(px(20.0))
                                    .py(px(14.0))
                                    .flex()
                                    .flex_row()
                                    .gap(px(14.0))
                                    .child(
                                        div()
                                            .w(px(3.0))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(to_gpui(m.error)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(to_gpui(m.error))
                                                    .child(format!(
                                                        "{} · {kind_label}",
                                                        sol.action_label
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .text_color(to_gpui(c.text))
                                                    .child(err.message.clone()),
                                            ),
                                    ),
                            )
                    }
                }
            }))
            // Compact Inline Plot directly inside the calculation card (230 px + Expand + Open in Graphing)
            .when_some(cell.inline_plot.clone(), |card, plot_entity| {
                let plot_cfg = cell.plot_config.clone().unwrap_or_else(|| PlotConfigDto {
                    kind: SceneKind::Curve2D,
                    expr: cell.input_canonical.clone(),
                    ..PlotConfigDto::default()
                });
                let roots_for_expand = extract_solver_root_markers(cell);
                let roots_for_studio = roots_for_expand.clone();
                let cfg_expand = plot_cfg.clone();
                let cfg_studio = plot_cfg.clone();
                let reset_ent = plot_entity.clone();
                let expand_lbl = if is_tr { "Büyüt" } else { "Expand" };
                let open_graph_lbl = if is_tr {
                    "Grafikte Aç"
                } else {
                    "Open in Graphing"
                };
                let reset_lbl = if is_tr { "Sıfırla" } else { "Reset" };
                let kind_lbl = match plot_cfg.kind {
                    SceneKind::Polar2D => {
                        if is_tr {
                            "Kutupsal 2D"
                        } else {
                            "Polar 2D"
                        }
                    }
                    _ => "2D",
                };
                let needs_div = !cell.solutions.is_empty() || is_running_progress || is_cancelled;

                card.when(needs_div, |col| {
                    col.child(div().w_full().h(px(1.0)).bg(to_gpui(c.border)))
                })
                .child(
                    div()
                        .w_full()
                        .px(px(20.0))
                        .py(px(14.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .min_w(px(0.0))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded_full()
                                                .bg(to_gpui(c.bg))
                                                .border_1()
                                                .border_color(to_gpui(c.border))
                                                .text_size(px(10.5))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(to_gpui(c.muted))
                                                .child(kind_lbl),
                                        )
                                        .child(
                                            div()
                                                .min_w(px(0.0))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .font_family(CODE_FONT_FAMILY)
                                                .text_size(px(12.0))
                                                .text_color(to_gpui(c.text))
                                                .child(plot_cfg.expr.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "inline-plot-reset-{cell_id}"
                                                )))
                                                .cursor_pointer()
                                                .px(px(8.0))
                                                .py(px(3.0))
                                                .rounded(px(7.0))
                                                .bg(to_gpui(c.bg))
                                                .border_1()
                                                .border_color(to_gpui(c.border))
                                                .text_size(px(11.0))
                                                .text_color(to_gpui(c.muted))
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    reset_ent.update(cx, |pv, cx| {
                                                        pv.reset_view(cx);
                                                    });
                                                }))
                                                .child(reset_lbl),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "inline-plot-expand-{cell_id}"
                                                )))
                                                .cursor_pointer()
                                                .px(px(9.0))
                                                .py(px(3.0))
                                                .rounded(px(7.0))
                                                .bg(to_gpui(c.bg))
                                                .border_1()
                                                .border_color(to_gpui(c.border))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(to_gpui(c.text))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_fullscreen_plot(
                                                        &cfg_expand,
                                                        roots_for_expand.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(ui_icon(
                                                    UiIcon::Expand,
                                                    12.0,
                                                    to_gpui(c.text),
                                                ))
                                                .child(expand_lbl),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "inline-plot-studio-{cell_id}"
                                                )))
                                                .cursor_pointer()
                                                .px(px(9.0))
                                                .py(px(3.0))
                                                .rounded(px(7.0))
                                                .bg(to_gpui(c.chip_primary_bg))
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(to_gpui(c.chip_primary_text))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_in_graphing(
                                                        &cfg_studio,
                                                        roots_for_studio.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(open_graph_lbl),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(232.0))
                                .rounded(px(10.0))
                                .border_1()
                                .border_color(to_gpui(c.border))
                                .overflow_hidden()
                                .child(plot_entity),
                        ),
                )
            })
    }

    /// Microsoft Mathematics 4.0-style left collapsible 6-tab 2D visual keypad (`284 px` wide).
    fn render_left_keypad(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let title = if is_tr {
            "Matematik Klavyesi"
        } else {
            "Math Keypad"
        };
        let tab_hint = "Tab → □";
        let active_tab = self.keypad_tab;

        let keypad_entries: Vec<_> = {
            let canon_cfg = ParseConfig::default();
            let mut cache = self.math_cache.borrow_mut();
            active_tab
                .keys()
                .iter()
                .map(|key| {
                    let max_w = match key.width {
                        KeypadWidth::Compact => 48.0,
                        KeypadWidth::Standard => 70.0,
                        KeypadWidth::Wide => 112.0,
                    };
                    let mbox = match key.face {
                        KeypadFace::Math2D(code) => cache.layout_code_fitted(
                            code,
                            &canon_cfg,
                            16.5,
                            11.5,
                            max_w,
                            ColorRole::Ink,
                        ),
                        KeypadFace::Symbol(_) => None,
                    };
                    (*key, mbox)
                })
                .collect()
        };

        div()
            .w(px(284.0))
            .flex_shrink_0()
            .h_full()
            .bg(to_gpui(c.sidebar))
            .border_r_1()
            .border_color(to_gpui(c.border))
            .flex()
            .flex_col()
            // Top header: title + Tab→□ badge + collapse button
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(12.0))
                    .pt(px(11.0))
                    .pb(px(9.0))
                    .border_b_1()
                    .border_color(to_gpui(c.border))
                    .flex()
                    .flex_col()
                    .gap(px(9.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(ui_icon(UiIcon::Keyboard, 14.0, to_gpui(c.muted)))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.text))
                                            .child(title),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .bg(to_gpui(c.card))
                                            .border_1()
                                            .border_color(to_gpui(c.border))
                                            .text_size(px(10.0))
                                            .text_color(to_gpui(c.muted))
                                            .child(tab_hint),
                                    )
                                    .child(
                                        div()
                                            .id("keypad-close")
                                            .cursor_pointer()
                                            .w(px(22.0))
                                            .h(px(22.0))
                                            .rounded(px(6.0))
                                            .bg(to_gpui(c.card))
                                            .border_1()
                                            .border_color(to_gpui(c.border))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.keypad_open = false;
                                                let h = this.input.focus_handle(cx);
                                                window.focus(&h, cx);
                                                cx.notify();
                                            }))
                                            .child(ui_icon(UiIcon::Close, 11.5, to_gpui(c.muted))),
                                    ),
                            ),
                    )
                    // 6 structured category tabs (neat 2 rows × 3 cols)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .children(KeypadTab::ALL.into_iter().enumerate().map(|(t_idx, tab)| {
                                let selected = tab == active_tab;
                                div()
                                    .id(("keypad-tab", t_idx))
                                    .cursor_pointer()
                                    .w(px(83.0))
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(to_gpui(if selected {
                                        c.chip_primary_bg
                                    } else {
                                        c.card
                                    }))
                                    .border_1()
                                    .border_color(to_gpui(if selected {
                                        c.chip_primary_bg
                                    } else {
                                        c.border
                                    }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .font_weight(if selected {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(to_gpui(if selected {
                                        c.chip_primary_text
                                    } else {
                                        c.text
                                    }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.keypad_tab = tab;
                                        cx.notify();
                                    }))
                                    .child(tab.label(self.lang))
                            })),
                    ),
            )
            // Scrollable 2D STIX keycap grid (inner flex_shrink_0 guarantees clean Taffy scroll)
            .child(
                div()
                    .id("keypad-grid-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .p(px(10.0))
                            .flex()
                            .flex_wrap()
                            .items_stretch()
                            .gap(px(6.0))
                            .children(keypad_entries.into_iter().enumerate().map(
                                |(k_idx, (key, mbox))| {
                                    let template = key.template;
                                    let caption = key.caption(self.lang);
                                    let is_compact = key.width == KeypadWidth::Compact;
                                    let tile_w = match key.width {
                                        KeypadWidth::Compact => px(59.0),
                                        KeypadWidth::Standard => px(81.0),
                                        KeypadWidth::Wide => px(124.0),
                                    };
                                    let face_fallback = match key.face {
                                        KeypadFace::Math2D(s) | KeypadFace::Symbol(s) => s,
                                    };
                                    let face_el = match mbox {
                                        Some(boxed) => div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(render_math_box(boxed, theme)),
                                        None => div()
                                            .font_family(MATH_FONT_FAMILY)
                                            .text_size(px(if is_compact { 18.0 } else { 16.5 }))
                                            .font_weight(if is_compact {
                                                gpui::FontWeight::MEDIUM
                                            } else {
                                                gpui::FontWeight::NORMAL
                                            })
                                            .text_color(to_gpui(c.text))
                                            .child(face_fallback),
                                    };

                                    div()
                                        .id(("keypad-key", k_idx))
                                        .cursor_pointer()
                                        .flex_shrink_0()
                                        .w(tile_w)
                                        .min_h(px(if is_compact { 38.0 } else { 54.0 }))
                                        .px(px(5.0))
                                        .py(px(if is_compact { 6.0 } else { 7.0 }))
                                        .rounded(px(9.0))
                                        .bg(to_gpui(c.card))
                                        .border_1()
                                        .border_color(to_gpui(c.border))
                                        .hover(move |s| {
                                            s.bg(to_gpui(theme.math.exact_badge))
                                                .border_color(to_gpui(c.primary.with_alpha(0.45)))
                                        })
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(3.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.input.update(cx, |inp, cx| {
                                                inp.insert_template(template, window, cx);
                                            });
                                            let handle = this.input.focus_handle(cx);
                                            window.focus(&handle, cx);
                                        }))
                                        .child(
                                            div()
                                                .min_h(px(if is_compact { 22.0 } else { 28.0 }))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(face_el),
                                        )
                                        .when(!caption.is_empty(), |tile| {
                                            tile.child(
                                                div()
                                                    .text_size(px(9.5))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(to_gpui(c.muted))
                                                    .child(caption),
                                            )
                                        })
                                },
                            )),
                    ),
            )
    }

    /// Unified tall 2-tier worksheet composer (zero `2D | Code` split!):
    /// - Top tier: live, large `STIX Two Math` 2D math preview with horizontal scroll + clickable `□` slots.
    /// - Bottom tier: seamless direct typing row (`←`/`→`/`Home`/`End`/`Shift+Arrow`/`Ctrl+A/C/V`/`Tab`).
    fn render_bottom_bar(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let dec_label = self
            .decimal_setting
            .localized_label(&self.locale, self.lang);
        let run_label = self.locale.get("chips.evaluate", "Evaluate").to_owned();
        let preview_empty_hint = if is_tr {
            "Canlı 2D önizleme — aşağıya yazın veya soldaki klavyeden sembol seçin"
        } else {
            "Live 2D preview — type below or click symbols from the left keypad"
        };

        let input_focused = self.input.focus_handle(cx).is_focused(window);
        let raw_text = self.input.read(cx).text().to_owned();
        let sel_range = self.input.read(cx).selected_range();
        let mark = self.decimal_setting.resolved_mark(self.lang);

        // Compute live interactive 2D MathBox + clickable `□` slot hit targets for the top tier.
        // Normalize comma-decimal input to canonical dot-decimal (1-byte-for-1-byte, preserving
        // exact UTF-8 byte offsets for `□` slots & cursor!) so keypad templates like
        // `integrate(□, x)`, `limit(□, x, □)`, `[[□, □], [□, □]]` render full 2D math in Turkish
        // `Auto (,)` mode as well as English `.` mode!
        let preview_state = if !raw_text.trim().is_empty() && raw_text.len() <= 320 {
            let normalized = normalize_input_to_dot(&raw_text, mark);
            let parsed = parse(&normalized, &ParseConfig::default());
            if parsed.ast.has_errors() {
                None
            } else {
                let dnode = surface_ast_to_dnode(&parsed.ast);
                let metrics = MathMetrics::stix_two_math();
                let mut raw_box = layout_dnode_with_role(&dnode, 22.0, &metrics, ColorRole::Ink);
                attach_source_spans(&parsed.ast, &mut raw_box);
                let mbox = Arc::new(raw_box);
                let text_slots: Vec<std::ops::Range<usize>> = raw_text
                    .match_indices(SLOT_PLACEHOLDER)
                    .map(|(idx, _)| idx..idx + SLOT_PLACEHOLDER.len())
                    .collect();
                let visual_slots = map_visual_slots(&dnode, &text_slots);
                let active_slot = visual_slots.iter().position(|r| *r == sel_range);

                let mut slot_hits = Vec::new();
                let mut slot_idx = 0usize;
                for item in &mbox.items {
                    if let LayoutItem::SlotBox {
                        x,
                        y,
                        width,
                        height,
                        ..
                    } = item
                    {
                        if let Some(range) = visual_slots.get(slot_idx) {
                            slot_hits.push((*x, *y, *width, *height, range.clone()));
                        }
                        slot_idx += 1;
                    }
                }
                Some((mbox, active_slot, slot_hits))
            }
        } else {
            None
        };

        let card_border = if input_focused {
            c.primary.with_alpha(0.65)
        } else {
            c.border
        };

        div()
            .w_full()
            .flex_shrink_0()
            .px(px(24.0))
            .pt(px(10.0))
            .pb(px(14.0))
            .bg(to_gpui(c.canvas))
            .border_t_1()
            .border_color(to_gpui(c.border))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(780.0))
                    .min_h(px(98.0))
                    .rounded(px(14.0))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(card_border))
                    .shadow(card_shadow(theme))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    // Top Tier: Live STIX Two Math 2D Preview (horizontally scrollable + clickable □ slots)
                    .child(
                        div()
                            .id("input-2d-preview-scroll")
                            .w_full()
                            .min_h(px(52.0))
                            .max_h(px(164.0))
                            .overflow_scroll()
                            .px(px(16.0))
                            .py(px(8.0))
                            .bg(to_gpui(c.step_bg.with_alpha(0.55)))
                            .flex()
                            .items_center()
                            .child(match preview_state {
                                Some((mbox, active_slot, slot_hits)) => {
                                    let box_w = mbox.width + 8.0;
                                    let box_h = mbox.height() + 8.0;
                                    let mbox_paint = Arc::clone(&mbox);
                                    let preview_theme = theme.clone();
                                    div()
                                        .relative()
                                        .flex_shrink_0()
                                        .w(px(box_w))
                                        .h(px(box_h))
                                        .child(
                                            canvas(
                                                |bounds, _, _| bounds,
                                                move |bounds, _, window, cx| {
                                                    paint_math_box_interactive(
                                                        &mbox_paint,
                                                        Bounds::new(
                                                            point(
                                                                bounds.origin.x + px(4.0),
                                                                bounds.origin.y + px(4.0),
                                                            ),
                                                            size(
                                                                px(mbox_paint.width),
                                                                px(mbox_paint.height()),
                                                            ),
                                                        ),
                                                        &preview_theme,
                                                        active_slot,
                                                        if active_slot.is_none() && input_focused {
                                                            Some(sel_range.end)
                                                        } else {
                                                            None
                                                        },
                                                        if active_slot.is_none()
                                                            && !sel_range.is_empty()
                                                        {
                                                            Some((sel_range.start, sel_range.end))
                                                        } else {
                                                            None
                                                        },
                                                        input_focused && active_slot.is_none(),
                                                        window,
                                                        cx,
                                                    );
                                                },
                                            )
                                            .size_full(),
                                        )
                                        .children(slot_hits.into_iter().enumerate().map(
                                            |(idx, (sx, sy, sw, sh, range))| {
                                                div()
                                                    .id(("preview-slot-hit", idx))
                                                    .cursor_pointer()
                                                    .absolute()
                                                    .left(px(sx + 2.0))
                                                    .top(px(sy + 2.0))
                                                    .w(px(sw + 4.0))
                                                    .h(px(sh + 4.0))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.input.update(cx, |inp, cx| {
                                                                inp.select_range(
                                                                    range.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            });
                                                            let h = this.input.focus_handle(cx);
                                                            window.focus(&h, cx);
                                                        },
                                                    ))
                                            },
                                        ))
                                }
                                None if raw_text.trim().is_empty() => div()
                                    .flex_shrink_0()
                                    .text_size(px(12.5))
                                    .text_color(to_gpui(c.muted))
                                    .child(preview_empty_hint),
                                None => div()
                                    .flex_shrink_0()
                                    .font_family(MATH_FONT_FAMILY)
                                    .text_size(px(19.0))
                                    .text_color(to_gpui(c.muted))
                                    .child(raw_text),
                            }),
                    )
                    // Clean internal hairline between 2D live preview and direct editing row
                    .child(div().w_full().h(px(1.0)).bg(to_gpui(c.border)))
                    // Bottom Tier: Seamless direct text editor + decimal toggle + primary Evaluate CTA
                    .child(
                        div()
                            .w_full()
                            .px(px(8.0))
                            .py(px(6.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().flex_1().min_w(px(0.0)).child(self.input.clone()))
                            .child(
                                div()
                                    .id("btn-decimal-sep")
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(8.0))
                                    .bg(to_gpui(c.bg))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .text_size(px(12.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(to_gpui(c.muted))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.decimal_setting = this.decimal_setting.next();
                                        this.sync_input_appearances(cx);
                                        this.persist_prefs(cx);
                                        cx.notify();
                                    }))
                                    .child(dec_label),
                            )
                            .child(
                                div()
                                    .id("btn-run-expr")
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px(px(16.0))
                                    .py(px(7.0))
                                    .rounded(px(8.0))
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
                    ),
            )
    }

    fn render_command_palette(
        &self,
        theme: &Theme,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let active_cat = self.palette_category;
        let refs = search_math_reference_by_category(&self.palette_query, active_cat);
        let cmds = if matches!(active_cat, RefCategory::All | RefCategory::Commands) {
            self.filtered_palette_items()
        } else {
            Vec::new()
        };
        let no_results = refs.is_empty() && cmds.is_empty();
        let selected_ref = self
            .palette_selected_ref_id
            .and_then(|id| refs.iter().copied().find(|r| r.id == id))
            .or_else(|| refs.first().copied());

        let cmd_section_label = if is_tr {
            "KOMUTLAR & AYARLAR"
        } else {
            "COMMANDS & SETTINGS"
        };
        let what_heading = if is_tr {
            "Neyi hesaplar?"
        } else {
            "What it computes"
        };
        let params_heading = if is_tr {
            "Parametre Rehberi"
        } else {
            "Parameter Guide"
        };
        let usage_heading = if is_tr {
            "Nasıl kullanılır?"
        } else {
            "How to use & syntax"
        };
        let insert_btn_label = if is_tr {
            "Şablonu ekle"
        } else {
            "Insert template"
        };
        let try_btn_label = if is_tr {
            "Örneği dene"
        } else {
            "Try example"
        };
        let open_tool_label = if is_tr {
            "Etkileşimli Aracı Aç"
        } else {
            "Open Interactive Tool"
        };
        let example_prefix = if is_tr { "Örnek: " } else { "Example: " };
        let no_matches_label = if is_tr {
            "Eşleşen formül veya komut bulunamadı."
        } else {
            "No matching formula or command found."
        };

        // Group filtered reference entries by category for clean section headers.
        let grouped_refs: Vec<(RefCategory, Vec<&'static MathReferenceEntry>)> =
            if active_cat == RefCategory::All {
                RefCategory::REFERENCE_GROUPS
                    .into_iter()
                    .filter_map(|cat| {
                        let items: Vec<_> = refs
                            .iter()
                            .copied()
                            .filter(|e| e.category() == cat)
                            .collect();
                        if items.is_empty() {
                            None
                        } else {
                            Some((cat, items))
                        }
                    })
                    .collect()
            } else if refs.is_empty() {
                Vec::new()
            } else {
                vec![(active_cat, refs.clone())]
            };

        let detail_formula_box = selected_ref.and_then(|entry| {
            self.math_cache.borrow_mut().layout_code_fitted(
                entry.formula_code,
                &ParseConfig::default(),
                23.0,
                13.5,
                380.0,
                ColorRole::Ink,
            )
        });

        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.36))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                this.palette_open = false;
                window.focus(&this.input.focus_handle(cx), cx);
                cx.notify();
            }))
            .flex()
            .justify_center()
            .pt(px(36.0))
            .pb(px(28.0))
            .px(px(20.0))
            .child(
                div()
                    .w(px(900.0))
                    .max_w_full()
                    .h(px(648.0))
                    .max_h_full()
                    .p(px(16.0))
                    .rounded(px(theme.radii.panel))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    // Search header + Esc close pill
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().flex_1().min_w(px(0.0)).child(self.palette_input.clone()))
                            .child(
                                div()
                                    .id("palette-esc-close")
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(8.0))
                                    .bg(to_gpui(c.bg))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(to_gpui(c.muted))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_or_close(window, cx);
                                    }))
                                    .child("Esc"),
                            ),
                    )
                    // 8-Tab Category Filter Bar
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .children(RefCategory::FILTER_TABS.into_iter().enumerate().map(
                                |(idx, cat)| {
                                    let is_active = active_cat == cat;
                                    div()
                                        .id(("palette-cat", idx))
                                        .cursor_pointer()
                                        .px(px(10.0))
                                        .py(px(4.5))
                                        .rounded_full()
                                        .bg(to_gpui(if is_active {
                                            c.chip_primary_bg
                                        } else {
                                            c.bg
                                        }))
                                        .border_1()
                                        .border_color(to_gpui(if is_active {
                                            c.chip_primary_bg
                                        } else {
                                            c.border
                                        }))
                                        .text_size(px(11.5))
                                        .font_weight(if is_active {
                                            gpui::FontWeight::SEMIBOLD
                                        } else {
                                            gpui::FontWeight::MEDIUM
                                        })
                                        .text_color(to_gpui(if is_active {
                                            c.chip_primary_text
                                        } else {
                                            c.text
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.palette_category = cat;
                                            this.palette_selected_ref_id = None;
                                            cx.notify();
                                        }))
                                        .child(cat.label(self.lang))
                                },
                            )),
                    )
                    // Split body: left grouped scrollable catalog + right rich 2D Reference detail pane
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .w_full()
                            .overflow_hidden()
                            .flex()
                            .flex_row()
                            .gap(px(14.0))
                            // Left: Scrollable Categorized Math Reference + Commands list
                            .child(
                                div()
                                    .id("palette-list")
                                    .w(px(336.0))
                                    .min_w(px(0.0))
                                    .flex_shrink_0()
                                    .h_full()
                                    .overflow_y_scroll()
                                    .overflow_x_hidden()
                                    .child(
                                        div()
                                            .w_full()
                                            .flex_shrink_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .children(grouped_refs.into_iter().enumerate().map(
                                                |(g_idx, (cat, entries))| {
                                                    let heading = format!(
                                                        "{} ({})",
                                                        cat.label(self.lang).to_uppercase(),
                                                        entries.len()
                                                    );
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .px(px(6.0))
                                                                .pt(px(if g_idx == 0 {
                                                                    2.0
                                                                } else {
                                                                    8.0
                                                                }))
                                                                .pb(px(2.0))
                                                                .text_size(px(10.0))
                                                                .font_weight(
                                                                    gpui::FontWeight::SEMIBOLD,
                                                                )
                                                                .text_color(to_gpui(c.muted))
                                                                .child(heading),
                                                        )
                                                        .children(entries.into_iter().enumerate().map(
                                                            |(idx, entry)| {
                                                                let is_selected = selected_ref
                                                                    .is_some_and(|s| s.id == entry.id);
                                                                div()
                                                                    .id((
                                                                        "palette-ref",
                                                                        g_idx * 100 + idx,
                                                                    ))
                                                                    .cursor_pointer()
                                                                    .flex_shrink_0()
                                                                    .px(px(11.0))
                                                                    .py(px(8.0))
                                                                    .rounded(px(9.0))
                                                                    .bg(to_gpui(if is_selected {
                                                                        theme.math.exact_badge
                                                                    } else {
                                                                        c.step_bg
                                                                    }))
                                                                    .border_1()
                                                                    .border_color(to_gpui(
                                                                        if is_selected {
                                                                            c.primary.with_alpha(0.38)
                                                                        } else {
                                                                            c.border
                                                                        },
                                                                    ))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .gap(px(8.0))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.palette_selected_ref_id =
                                                                                Some(entry.id);
                                                                            cx.notify();
                                                                        },
                                                                    ))
                                                                    .child(
                                                                        div()
                                                                            .min_w(px(0.0))
                                                                            .overflow_hidden()
                                                                            .text_size(px(12.5))
                                                                            .font_weight(
                                                                                if is_selected {
                                                                                    gpui::FontWeight::SEMIBOLD
                                                                                } else {
                                                                                    gpui::FontWeight::MEDIUM
                                                                                },
                                                                            )
                                                                            .text_color(to_gpui(
                                                                                if is_selected {
                                                                                    theme.math.exact
                                                                                } else {
                                                                                    c.text
                                                                                },
                                                                            ))
                                                                            .child(
                                                                                entry.title(
                                                                                    self.lang,
                                                                                ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_shrink_0()
                                                                            .font_family(
                                                                                CODE_FONT_FAMILY,
                                                                            )
                                                                            .text_size(px(10.5))
                                                                            .text_color(to_gpui(
                                                                                c.muted,
                                                                            ))
                                                                            .child(
                                                                                entry.syntax_badge,
                                                                            ),
                                                                    )
                                                            },
                                                        ))
                                                },
                                            ))
                                            .when(!cmds.is_empty(), |col| {
                                                col.child(
                                                    div()
                                                        .px(px(6.0))
                                                        .pt(px(8.0))
                                                        .pb(px(2.0))
                                                        .text_size(px(10.0))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(to_gpui(c.muted))
                                                        .child(cmd_section_label),
                                                )
                                                .children(cmds.into_iter().enumerate().map(
                                                    |(idx, item)| {
                                                        let cmd = item.cmd;
                                                        div()
                                                            .id(("palette-item", idx))
                                                            .cursor_pointer()
                                                            .flex_shrink_0()
                                                            .px(px(11.0))
                                                            .py(px(8.0))
                                                            .rounded(px(9.0))
                                                            .bg(to_gpui(c.step_bg))
                                                            .border_1()
                                                            .border_color(to_gpui(c.border))
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(8.0))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.execute_palette_cmd(
                                                                        cmd.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .min_w(px(0.0))
                                                                    .text_size(px(12.5))
                                                                    .text_color(to_gpui(c.text))
                                                                    .child(render_inline_math_label(
                                                                        &item.title,
                                                                        13.5,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .text_size(px(10.5))
                                                                    .text_color(to_gpui(c.muted))
                                                                    .child(item.hint),
                                                            )
                                                    },
                                                ))
                                            })
                                            .when(no_results, |col| {
                                                col.child(
                                                    div()
                                                        .p(px(12.0))
                                                        .text_size(px(12.5))
                                                        .text_color(to_gpui(c.muted))
                                                        .child(no_matches_label),
                                                )
                                            }),
                                    ),
                            )
                            // Right: Rich 2D Math Reference Detail Panel + Parameter Guide + Interactive Tool Launcher
                            .when_some(selected_ref, |row, entry| {
                                let interactive = entry.interactive_target();
                                let params_text = entry.params_guide(self.lang);
                                let cat_badge = entry.category().label(self.lang);
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .h_full()
                                        .overflow_hidden()
                                        .p(px(18.0))
                                        .rounded(px(14.0))
                                        .bg(to_gpui(c.step_bg))
                                        .border_1()
                                        .border_color(to_gpui(c.border))
                                        .flex()
                                        .flex_col()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .id("palette-detail-scroll")
                                                .flex_1()
                                                .min_h(px(0.0))
                                                .w_full()
                                                .overflow_y_scroll()
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex_shrink_0()
                                                        .min_w(px(0.0))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(11.0))
                                                        // Title + Category & Syntax badges
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w(px(0.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(8.0))
                                                                .child(
                                                                    div()
                                                                        .min_w(px(0.0))
                                                                        .overflow_hidden()
                                                                        .text_size(px(16.0))
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(to_gpui(c.text))
                                                                        .child(
                                                                            entry.title(self.lang),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(6.0))
                                                                        .child(
                                                                            div()
                                                                                .px(px(7.0))
                                                                                .py(px(2.5))
                                                                                .rounded_full()
                                                                                .bg(to_gpui(
                                                                                    theme
                                                                                        .math
                                                                                        .exact_badge,
                                                                                ))
                                                                                .text_size(px(10.5))
                                                                                .font_weight(
                                                                                    gpui::FontWeight::SEMIBOLD,
                                                                                )
                                                                                .text_color(
                                                                                    to_gpui(
                                                                                        theme
                                                                                            .math
                                                                                            .exact,
                                                                                    ),
                                                                                )
                                                                                .child(cat_badge),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .px(px(8.0))
                                                                                .py(px(2.5))
                                                                                .rounded_full()
                                                                                .bg(to_gpui(c.card))
                                                                                .border_1()
                                                                                .border_color(
                                                                                    to_gpui(
                                                                                        c.border,
                                                                                    ),
                                                                                )
                                                                                .font_family(
                                                                                    CODE_FONT_FAMILY,
                                                                                )
                                                                                .text_size(px(11.0))
                                                                                .font_weight(
                                                                                    gpui::FontWeight::MEDIUM,
                                                                                )
                                                                                .text_color(
                                                                                    to_gpui(c.text),
                                                                                )
                                                                                .child(
                                                                                    entry
                                                                                        .syntax_badge,
                                                                                ),
                                                                        ),
                                                                ),
                                                        )
                                                        // Real 2D MathView formula showcase card
                                                        .child(
                                                            div()
                                                                .id("palette-formula-showcase")
                                                                .w_full()
                                                                .min_w(px(0.0))
                                                                .px(px(14.0))
                                                                .py(px(12.0))
                                                                .rounded(px(12.0))
                                                                .bg(to_gpui(c.card))
                                                                .border_1()
                                                                .border_color(to_gpui(c.border))
                                                                .overflow_x_scroll()
                                                                .child(
                                                                    div()
                                                                        .min_w_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .child(
                                                                            match detail_formula_box
                                                                            {
                                                                                Some(boxed) => {
                                                                                    render_math_box(
                                                                                        boxed,
                                                                                        theme,
                                                                                    )
                                                                                }
                                                                                None => div()
                                                                                    .font_family(
                                                                                        MATH_FONT_FAMILY,
                                                                                    )
                                                                                    .text_size(px(
                                                                                        20.0,
                                                                                    ))
                                                                                    .text_color(
                                                                                        to_gpui(
                                                                                            c.text,
                                                                                        ),
                                                                                    )
                                                                                    .child(
                                                                                        entry
                                                                                            .formula_code,
                                                                                    ),
                                                                            },
                                                                        ),
                                                                ),
                                                        )
                                                        // What it computes
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(3.0))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.0))
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(to_gpui(
                                                                            c.muted,
                                                                        ))
                                                                        .child(what_heading),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(13.0))
                                                                        .text_color(to_gpui(c.text))
                                                                        .child(
                                                                            entry.what(self.lang),
                                                                        ),
                                                                ),
                                                        )
                                                        // Parameter Guide (explains every argument clearly)
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .px(px(11.0))
                                                                .py(px(8.0))
                                                                .rounded(px(10.0))
                                                                .bg(to_gpui(c.card))
                                                                .border_1()
                                                                .border_color(to_gpui(
                                                                    c.primary.with_alpha(0.32),
                                                                ))
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(3.0))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(10.5))
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(to_gpui(
                                                                            c.primary,
                                                                        ))
                                                                        .child(params_heading),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.0))
                                                                        .text_color(to_gpui(c.text))
                                                                        .child(params_text),
                                                                ),
                                                        )
                                                        // How to use & concrete example
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(4.0))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.0))
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(to_gpui(
                                                                            c.muted,
                                                                        ))
                                                                        .child(usage_heading),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.5))
                                                                        .text_color(to_gpui(c.text))
                                                                        .child(
                                                                            entry.usage(self.lang),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .mt(px(4.0))
                                                                        .px(px(10.0))
                                                                        .py(px(6.0))
                                                                        .rounded(px(8.0))
                                                                        .bg(to_gpui(c.card))
                                                                        .border_1()
                                                                        .border_color(to_gpui(
                                                                            c.border,
                                                                        ))
                                                                        .font_family(
                                                                            CODE_FONT_FAMILY,
                                                                        )
                                                                        .text_size(px(12.0))
                                                                        .text_color(to_gpui(
                                                                            c.muted,
                                                                        ))
                                                                        .child(format!(
                                                                            "{example_prefix}{}",
                                                                            entry.example
                                                                        )),
                                                                ),
                                                        ),
                                                ),
                                        )
                                        // 1-click Insert Template + Try Example + Open Interactive Tool buttons
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .w_full()
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .child(
                                                            div()
                                                                .id("ref-insert-template")
                                                                .cursor_pointer()
                                                                .flex_1()
                                                                .px(px(12.0))
                                                                .py(px(8.5))
                                                                .rounded(px(10.0))
                                                                .bg(to_gpui(c.chip_primary_bg))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_size(px(12.5))
                                                                .font_weight(
                                                                    gpui::FontWeight::SEMIBOLD,
                                                                )
                                                                .text_color(to_gpui(
                                                                    c.chip_primary_text,
                                                                ))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.insert_reference_template(
                                                                            entry, window, cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(insert_btn_label),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("ref-try-example")
                                                                .cursor_pointer()
                                                                .flex_1()
                                                                .px(px(12.0))
                                                                .py(px(8.5))
                                                                .rounded(px(10.0))
                                                                .bg(to_gpui(c.card))
                                                                .border_1()
                                                                .border_color(to_gpui(c.border))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_size(px(12.5))
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .text_color(to_gpui(c.text))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.try_reference_example(
                                                                            entry, window, cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(try_btn_label),
                                                        ),
                                                )
                                                .when_some(interactive, |col, target| {
                                                    col.child(
                                                        div()
                                                            .id("ref-open-interactive-tool")
                                                            .cursor_pointer()
                                                            .w_full()
                                                            .px(px(12.0))
                                                            .py(px(8.0))
                                                            .rounded(px(10.0))
                                                            .bg(to_gpui(theme.math.exact_badge))
                                                            .border_1()
                                                            .border_color(to_gpui(
                                                                c.primary.with_alpha(0.36),
                                                            ))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap(px(6.0))
                                                            .text_size(px(12.5))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(to_gpui(theme.math.exact))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.open_interactive_target(
                                                                        target, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(open_tool_label),
                                                    )
                                                }),
                                        ),
                                )
                            }),
                    ),
            )
    }

    /// GeoGebra-style dedicated `Graphing` studio page: 280 px left multi-curve panel + 100%
    /// remaining interactive GPU `PlotView` canvas.
    fn render_graphing_page(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let add_btn_label = self.graph_mode.add_button_label(is_tr);
        let sidebar_title = self
            .graph_mode
            .sidebar_title(self.graph_studio.curves.len(), is_tr);
        let active_rich = self
            .graph_plot_view
            .read(cx)
            .active_rich_scene()
            .map(|(k, e)| (k, e.to_owned()));
        let empty_hint = if is_tr {
            "Grafik çizmek için yukarıdan bir fonksiyon veya kutupsal eğri ekleyin:"
        } else {
            "Add a Cartesian function or polar curve above to plot:"
        };
        let reset_lbl = if is_tr {
            "Görünümü sıfırla"
        } else {
            "Reset view"
        };
        let quick_examples = [
            "sin(x)",
            "x^2 - 2",
            "1 / (x - 1)",
            "r = 1 + cos(theta)",
            "r = cos(2*theta)",
        ];

        let curve_rows: Vec<_> = {
            let mut cache = self.math_cache.borrow_mut();
            let cfg = ParseConfig::default();
            self.graph_studio
                .curves
                .iter()
                .map(|spec| {
                    let mbox = cache.layout_code(&spec.expr, &cfg, 16.0, ColorRole::Ink);
                    (spec.clone(), mbox)
                })
                .collect()
        };

        div()
            .flex_1()
            .w_full()
            .min_h(px(0.0))
            .flex()
            .flex_row()
            // Left 280 px curve studio sidebar
            .child(
                div()
                    .w(px(292.0))
                    .flex_shrink_0()
                    .h_full()
                    .bg(to_gpui(c.sidebar))
                    .border_r_1()
                    .border_color(to_gpui(c.border))
                    .flex()
                    .flex_col()
                    // Sidebar header + quick "+ Add curve" input
                    .child(
                        div()
                            .flex_shrink_0()
                            .p(px(12.0))
                            .border_b_1()
                            .border_color(to_gpui(c.border))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                // Sprint 12 Graphing Studio Mode Switcher: 2D | 3D | Field | Complex
                                div()
                                    .w_full()
                                    .p(px(2.0))
                                    .rounded(px(9.0))
                                    .bg(to_gpui(c.bg))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .children(GraphMode::ALL.into_iter().enumerate().map(
                                        |(idx, mode)| {
                                            let active = self.graph_mode == mode;
                                            div()
                                                .id(("graph-mode-tab", idx))
                                                .flex_1()
                                                .cursor_pointer()
                                                .py(px(4.0))
                                                .rounded(px(7.0))
                                                .bg(to_gpui(if active {
                                                    c.chip_primary_bg
                                                } else {
                                                    c.bg
                                                }))
                                                .flex()
                                                .justify_center()
                                                .text_size(px(11.0))
                                                .font_weight(if active {
                                                    gpui::FontWeight::SEMIBOLD
                                                } else {
                                                    gpui::FontWeight::MEDIUM
                                                })
                                                .text_color(to_gpui(if active {
                                                    c.chip_primary_text
                                                } else {
                                                    c.muted
                                                }))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.switch_graph_mode(mode, cx);
                                                }))
                                                .child(mode.label(is_tr))
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.text))
                                            .child(sidebar_title),
                                    )
                                    .child(
                                        div()
                                            .id("graph-studio-reset")
                                            .cursor_pointer()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(6.0))
                                            .bg(to_gpui(c.card))
                                            .border_1()
                                            .border_color(to_gpui(c.border))
                                            .text_size(px(11.0))
                                            .text_color(to_gpui(c.muted))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.graph_plot_view.update(cx, |pv, cx| {
                                                    pv.reset_view(cx);
                                                });
                                            }))
                                            .child(reset_lbl),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .child(self.graph_input.clone()),
                                    )
                                    .child(
                                        div()
                                            .id("graph-add-curve-btn")
                                            .cursor_pointer()
                                            .flex_shrink_0()
                                            .px(px(10.0))
                                            .py(px(8.0))
                                            .rounded(px(9.0))
                                            .bg(to_gpui(c.chip_primary_bg))
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.chip_primary_text))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let text =
                                                    this.graph_input.read(cx).text().to_owned();
                                                this.add_curve_to_graphing(
                                                    &text,
                                                    Vec::new(),
                                                    false,
                                                    Some(window),
                                                    cx,
                                                );
                                            }))
                                            .child(add_btn_label),
                                    ),
                            ),
                    )
                    // Curve list (or quick starter pills when empty)
                    .child(
                        div()
                            .id("graph-curve-list")
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .p(px(10.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .when(self.graph_mode != GraphMode::Plot2D, |col| {
                                        let mode = self.graph_mode;
                                        let (hint, presets): (&str, &[(&str, SceneKind, &str)]) =
                                            match mode {
                                                GraphMode::Plot3D => (
                                                    if is_tr {
                                                        "Sürükleyerek 3B döndürün · tekerlek ile yakınlaştırın:"
                                                    } else {
                                                        "Drag to orbit 3D camera · scroll to zoom:"
                                                    },
                                                    &[
                                                        (
                                                            "Saddle z = x^2 - y^2",
                                                            SceneKind::Surface3D,
                                                            "x^2 - y^2",
                                                        ),
                                                        (
                                                            "Ripple sin(sqrt(x^2+y^2))",
                                                            SceneKind::Surface3D,
                                                            "sin(sqrt(x^2 + y^2))",
                                                        ),
                                                        (
                                                            "Helix Frenet (T,N,B)",
                                                            SceneKind::Frenet3D,
                                                            "[cos(t), sin(t), t/3]",
                                                        ),
                                                    ],
                                                ),
                                                GraphMode::Field => (
                                                    if is_tr {
                                                        "Vektör alanı, RK45 faz portresi, LP politopu & Modüler EC:"
                                                    } else {
                                                        "Vector fields, RK45 phase portraits, LP polytope & Modular EC:"
                                                    },
                                                    &[
                                                        (
                                                            "Rotation Field [-y, x]",
                                                            SceneKind::VectorField,
                                                            "[-y, x]",
                                                        ),
                                                        (
                                                            "Pendulum Phase [y, -sin(x)]",
                                                            SceneKind::PhasePortrait,
                                                            "[y, -sin(x)]",
                                                        ),
                                                        (
                                                            "LP Feasible Polytope",
                                                            SceneKind::LpPolytope,
                                                            "[[1, 0, 4], [0, 2, 12], [3, 2, 18]]",
                                                        ),
                                                        (
                                                            "Modular EC E(F_17)",
                                                            SceneKind::ModularEC,
                                                            "17, 2, 2",
                                                        ),
                                                    ],
                                                ),
                                                GraphMode::Complex => (
                                                    if is_tr {
                                                        "HSV faz & genlik konturlu Kompleks Domain Coloring:"
                                                    } else {
                                                        "HSV phase & modulus-contour Complex Domain Coloring:"
                                                    },
                                                    &[
                                                        (
                                                            "(z^2 - 1)/(z^2 + 1)",
                                                            SceneKind::DomainColoring,
                                                            "(z^2 - 1)/(z^2 + 1)",
                                                        ),
                                                        (
                                                            "Essential Pole exp(1/z)",
                                                            SceneKind::DomainColoring,
                                                            "exp(1/z)",
                                                        ),
                                                        (
                                                            "Complex sin(z)",
                                                            SceneKind::DomainColoring,
                                                            "sin(z)",
                                                        ),
                                                        (
                                                            "Roots of Unity z^3 - 1",
                                                            SceneKind::DomainColoring,
                                                            "z^3 - 1",
                                                        ),
                                                    ],
                                                ),
                                                GraphMode::Plot2D => ("", &[]),
                                            };
                                        col.child(
                                            div()
                                                .px(px(4.0))
                                                .text_size(px(11.5))
                                                .text_color(to_gpui(c.muted))
                                                .child(hint),
                                        )
                                        .children(presets.iter().enumerate().map(
                                            |(idx, &(label, kind, expr))| {
                                                let is_active = active_rich.as_ref().is_some_and(
                                                    |(ak, ae)| *ak == kind && ae == expr,
                                                );
                                                div()
                                                    .id(("graph-rich-preset", idx))
                                                    .cursor_pointer()
                                                    .flex_shrink_0()
                                                    .px(px(10.0))
                                                    .py(px(8.0))
                                                    .rounded(px(9.0))
                                                    .bg(to_gpui(if is_active {
                                                        theme.math.exact_badge
                                                    } else {
                                                        c.card
                                                    }))
                                                    .border_1()
                                                    .border_color(to_gpui(if is_active {
                                                        c.primary.with_alpha(0.45)
                                                    } else {
                                                        c.border
                                                    }))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.0))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.activate_rich_graph(
                                                            mode, kind, expr, cx,
                                                        );
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .font_weight(if is_active {
                                                                gpui::FontWeight::SEMIBOLD
                                                            } else {
                                                                gpui::FontWeight::MEDIUM
                                                            })
                                                            .text_color(to_gpui(if is_active {
                                                                theme.math.exact
                                                            } else {
                                                                c.text
                                                            }))
                                                            .child(label),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(CODE_FONT_FAMILY)
                                                            .text_size(px(10.5))
                                                            .text_color(to_gpui(c.muted))
                                                            .child(expr),
                                                    )
                                            },
                                        ))
                                    })
                                    .when(self.graph_mode == GraphMode::Plot2D && curve_rows.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .px(px(4.0))
                                                .text_size(px(12.0))
                                                .text_color(to_gpui(c.muted))
                                                .child(empty_hint),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(6.0))
                                                .children(quick_examples.into_iter().enumerate().map(
                                                    |(idx, ex)| {
                                                        div()
                                                            .id(("graph-quick-ex", idx))
                                                            .cursor_pointer()
                                                            .px(px(9.0))
                                                            .py(px(5.0))
                                                            .rounded(px(8.0))
                                                            .bg(to_gpui(c.card))
                                                            .border_1()
                                                            .border_color(to_gpui(c.border))
                                                            .font_family(CODE_FONT_FAMILY)
                                                            .text_size(px(11.5))
                                                            .text_color(to_gpui(c.text))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.add_curve_to_graphing(
                                                                        ex,
                                                                        Vec::new(),
                                                                        false,
                                                                        None,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(ex)
                                                    },
                                                )),
                                        )
                                    })
                                    .when(self.graph_mode == GraphMode::Plot2D, |col| {
                                        col.children(curve_rows.into_iter().map(|(spec, mbox)| {
                                        let curve_id = spec.id;
                                        let visible = spec.visible;
                                        let series_color =
                                            to_gpui(theme.plot[spec.color_index % theme.plot.len()]);
                                        let kind_tag = match spec.kind {
                                            SceneKind::Polar2D => "Polar",
                                            _ => "2D",
                                        };
                                        div()
                                            .flex_shrink_0()
                                            .w_full()
                                            .px(px(10.0))
                                            .py(px(9.0))
                                            .rounded(px(10.0))
                                            .bg(to_gpui(c.card))
                                            .border_1()
                                            .border_color(to_gpui(c.border))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(9.0))
                                                    // Clickable colored visibility dot
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "graph-vis-{curve_id}"
                                                            )))
                                                            .cursor_pointer()
                                                            .flex_shrink_0()
                                                            .w(px(16.0))
                                                            .h(px(16.0))
                                                            .rounded_full()
                                                            .bg(if visible {
                                                                series_color
                                                            } else {
                                                                to_gpui(c.card)
                                                            })
                                                            .border_2()
                                                            .border_color(series_color)
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.graph_studio
                                                                        .toggle_visible(curve_id);
                                                                    this.sync_graph_studio_plot(cx);
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .overflow_hidden()
                                                            .child(match mbox {
                                                                Some(boxed) => {
                                                                    render_math_box(boxed, theme)
                                                                }
                                                                None => div()
                                                                    .font_family(CODE_FONT_FAMILY)
                                                                    .text_size(px(12.5))
                                                                    .text_color(to_gpui(c.text))
                                                                    .child(spec.expr.clone()),
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .child(
                                                        div()
                                                            .px(px(5.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(to_gpui(c.bg))
                                                            .text_size(px(9.5))
                                                            .text_color(to_gpui(c.muted))
                                                            .child(kind_tag),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "graph-del-{curve_id}"
                                                            )))
                                                            .cursor_pointer()
                                                            .w(px(20.0))
                                                            .h(px(20.0))
                                                            .rounded(px(5.0))
                                                            .bg(to_gpui(c.bg))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.graph_studio
                                                                        .remove(curve_id);
                                                                    this.sync_graph_studio_plot(cx);
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(ui_icon(
                                                                UiIcon::Close,
                                                                11.0,
                                                                to_gpui(c.muted),
                                                            )),
                                                    ),
                                            )
                                        }))
                                    }),
                            ),
                    ),
            )
            // Right 100% remaining interactive multi-curve GPU PlotView canvas
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .child(self.graph_plot_view.clone()),
            )
    }

    /// Clean in-window fullscreen overlay modal for expanding an inline worksheet cell plot.
    fn render_fullscreen_plot_modal(
        &self,
        overlay: &FullscreenPlotOverlay,
        theme: &Theme,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let open_graph_lbl = if is_tr {
            "Grafikte Aç"
        } else {
            "Open in Graphing"
        };
        let reset_lbl = if is_tr { "Sıfırla" } else { "Reset" };
        let close_lbl = if is_tr { "Kapat (Esc)" } else { "Close (Esc)" };
        let cfg = PlotConfigDto {
            kind: overlay.kind,
            expr: overlay.title.clone(),
            ..PlotConfigDto::default()
        };
        let reset_view = overlay.view.clone();

        div()
            .id("fs-plot-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.42))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                this.fullscreen_plot = None;
                let h = this.input.focus_handle(cx);
                window.focus(&h, cx);
                cx.notify();
            }))
            .p(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size_full()
                    .rounded(px(theme.radii.panel))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(48.0))
                            .flex_shrink_0()
                            .px(px(16.0))
                            .rounded_t(px(theme.radii.panel - 1.0))
                            .border_b_1()
                            .border_color(to_gpui(c.border))
                            .bg(to_gpui(c.sidebar))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .font_family(CODE_FONT_FAMILY)
                                    .text_size(px(14.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(to_gpui(c.text))
                                    .child(overlay.title.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("fs-plot-reset")
                                            .cursor_pointer()
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .bg(to_gpui(c.card))
                                            .border_1()
                                            .border_color(to_gpui(c.border))
                                            .text_size(px(12.0))
                                            .text_color(to_gpui(c.muted))
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                reset_view.update(cx, PlotView::reset_view);
                                            }))
                                            .child(reset_lbl),
                                    )
                                    .child(
                                        div()
                                            .id("fs-plot-open-studio")
                                            .cursor_pointer()
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .bg(to_gpui(c.chip_primary_bg))
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(to_gpui(c.chip_primary_text))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_in_graphing(&cfg, Vec::new(), cx);
                                            }))
                                            .child(open_graph_lbl),
                                    )
                                    .child(
                                        div()
                                            .id("fs-plot-close")
                                            .cursor_pointer()
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .bg(to_gpui(c.card))
                                            .border_1()
                                            .border_color(to_gpui(c.border))
                                            .text_size(px(12.0))
                                            .text_color(to_gpui(c.text))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.fullscreen_plot = None;
                                                let h = this.input.focus_handle(cx);
                                                window.focus(&h, cx);
                                                cx.notify();
                                            }))
                                            .child(close_lbl),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .min_h(px(0.0))
                            .child(overlay.view.clone()),
                    ),
            )
    }

    /// On-demand `Courses / Dersler` curriculum catalog modal (`Ctrl+D` or `Ctrl+K → Courses`),
    /// surfacing all 5 departments / 34 undergraduate courses without cluttering the top bar.
    fn render_courses_modal(
        &self,
        theme: &Theme,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let header_title = if is_tr {
            "Dersler · 5 Bölüm, 34 Lisans Matematik Dersi"
        } else {
            "Courses · 5 Departments, 34 Undergraduate Courses"
        };
        let all_lbl = if is_tr { "Tümü (34)" } else { "All (34)" };
        let close_lbl = if is_tr { "Kapat (Esc)" } else { "Close (Esc)" };
        let matches = filter_courses(self.courses_dept, &self.courses_query);
        let active_dept = self.courses_dept;

        div()
            .id("courses-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.36))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                this.courses_open = false;
                window.focus(&this.input.focus_handle(cx), cx);
                cx.notify();
            }))
            .p(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(900.0))
                    .max_w_full()
                    .h(px(640.0))
                    .max_h_full()
                    .rounded(px(theme.radii.panel))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(18.0))
                            .py(px(12.0))
                            .rounded_t(px(theme.radii.panel - 1.0))
                            .border_b_1()
                            .border_color(to_gpui(c.border))
                            .bg(to_gpui(c.sidebar))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(to_gpui(c.text))
                                    .child(header_title),
                            )
                            .child(
                                div()
                                    .id("courses-close")
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(to_gpui(c.card))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .text_size(px(12.0))
                                    .text_color(to_gpui(c.muted))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.courses_open = false;
                                        window.focus(&this.input.focus_handle(cx), cx);
                                        cx.notify();
                                    }))
                                    .child(close_lbl),
                            ),
                    )
                    .child(
                        div()
                            .px(px(18.0))
                            .py(px(12.0))
                            .border_b_1()
                            .border_color(to_gpui(c.border))
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(self.courses_input.clone())
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("course-dept-all")
                                            .cursor_pointer()
                                            .px(px(10.0))
                                            .py(px(4.0))
                                            .rounded(px(999.0))
                                            .bg(to_gpui(if active_dept.is_none() {
                                                c.chip_primary_bg
                                            } else {
                                                c.bg
                                            }))
                                            .border_1()
                                            .border_color(to_gpui(c.border))
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(to_gpui(if active_dept.is_none() {
                                                c.chip_primary_text
                                            } else {
                                                c.muted
                                            }))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.courses_dept = None;
                                                cx.notify();
                                            }))
                                            .child(all_lbl),
                                    )
                                    .children(Department::ALL.into_iter().enumerate().map(
                                        |(idx, dept)| {
                                            let selected = active_dept == Some(dept);
                                            div()
                                                .id(("course-dept", idx))
                                                .cursor_pointer()
                                                .px(px(10.0))
                                                .py(px(4.0))
                                                .rounded(px(999.0))
                                                .bg(to_gpui(if selected {
                                                    c.chip_primary_bg
                                                } else {
                                                    c.bg
                                                }))
                                                .border_1()
                                                .border_color(to_gpui(c.border))
                                                .text_size(px(12.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(to_gpui(if selected {
                                                    c.chip_primary_text
                                                } else {
                                                    c.muted
                                                }))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.courses_dept = Some(dept);
                                                    cx.notify();
                                                }))
                                                .child(dept.label(self.lang))
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("courses-scroll")
                            .flex_1()
                            .min_h(px(0.0))
                            .w_full()
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .p(px(16.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .children(matches.into_iter().map(|course| {
                                        let is_active = course.status == CourseStatus::Active;
                                        div()
                                            .flex_shrink_0()
                                            .w_full()
                                            .p(px(14.0))
                                    .rounded(px(theme.radii.card))
                                    .bg(to_gpui(c.bg))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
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
                                                            .text_size(px(11.0))
                                                            .font_family(CODE_FONT_FAMILY)
                                                            .text_color(to_gpui(c.muted))
                                                            .child(format!(
                                                                "#{:02}",
                                                                course.number
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(14.0))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(to_gpui(c.text))
                                                            .child(course.title(self.lang)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded(px(999.0))
                                                    .bg(to_gpui(if is_active {
                                                        c.chip_primary_bg
                                                    } else {
                                                        c.card
                                                    }))
                                                    .border_1()
                                                    .border_color(to_gpui(c.border))
                                                    .text_size(px(11.0))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(to_gpui(if is_active {
                                                        c.chip_primary_text
                                                    } else {
                                                        c.muted
                                                    }))
                                                    .child(course.status.badge(self.lang)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(to_gpui(c.muted))
                                            .child(course.topics(self.lang)),
                                    )
                                    .child(
                                        div()
                                            .mt(px(2.0))
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.0))
                                            .children(course.examples.iter().enumerate().map(
                                                |(e_idx, ex)| {
                                                    let code = ex.code;
                                                    let action = ex.action;
                                                    let btn_tag = match (action, is_tr) {
                                                        (CourseExampleAction::Worksheet, true) => {
                                                            "Defterde Dene"
                                                        }
                                                        (CourseExampleAction::Worksheet, false) => {
                                                            "Try in Worksheet"
                                                        }
                                                        (_, true) => "Grafikte Aç",
                                                        (_, false) => "Open in Graphing",
                                                    };
                                                    div()
                                                        .id((
                                                            "course-ex",
                                                            (usize::from(course.number) << 4)
                                                                | e_idx,
                                                        ))
                                                        .cursor_pointer()
                                                        .px(px(10.0))
                                                        .py(px(4.0))
                                                        .rounded(px(8.0))
                                                        .bg(to_gpui(c.card))
                                                        .border_1()
                                                        .border_color(to_gpui(c.border))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.run_course_example(
                                                                    code, action, window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .text_color(to_gpui(c.text))
                                                                .child(ex.label(self.lang)),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.0))
                                                                .text_color(to_gpui(c.muted))
                                                                .child(format!("· {btn_tag}")),
                                                        )
                                                },
                                            )),
                                    )
                                    })),
                            ),
                    ),
            )
    }
}

impl Render for MathrixWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = cx.global::<AppTheme>().theme.clone();
        let c = theme.colors;
        let is_empty = self.cells.is_empty();
        let is_worksheet = self.active_page == AppPage::Worksheet;
        let cell_views: Vec<_> = if is_worksheet {
            self.cells
                .iter()
                .map(|cell| self.render_cell(cell, &theme, cx))
                .collect()
        } else {
            Vec::new()
        };

        let status_banner = self.status_banner.clone();
        let fs_overlay = self.fullscreen_plot.clone();

        div()
            .size_full()
            .font_family(UI_FONT_FAMILY)
            .flex()
            .flex_col()
            .relative()
            .bg(to_gpui(c.canvas))
            .text_color(to_gpui(c.text))
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_open_palette))
            .on_action(cx.listener(Self::on_open_courses))
            .on_action(cx.listener(Self::on_cancel_action))
            .on_action(cx.listener(Self::on_save_worksheet))
            .on_action(cx.listener(Self::on_open_worksheet))
            .child(self.render_top_bar(&theme, cx))
            .when_some(status_banner, |root, msg| {
                root.child(
                    div()
                        .w_full()
                        .px(px(14.0))
                        .py(px(5.0))
                        .bg(to_gpui(c.step_bg))
                        .border_b_1()
                        .border_color(to_gpui(c.border))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(to_gpui(c.muted))
                                .child(msg),
                        )
                        .child(
                            div()
                                .id("dismiss-status-banner")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.status_banner = None;
                                    cx.notify();
                                }))
                                .child(ui_icon(UiIcon::Close, 11.5, to_gpui(c.muted))),
                        ),
                )
            })
            // Main Body: 4-Tab Studio (Worksheet | Graphing | Solvers | Proofs)
            .child(match self.active_page {
                AppPage::Worksheet => div()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
                    .when(self.keypad_open, |row| {
                        row.child(self.render_left_keypad(&theme, cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .min_h(px(0.0))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex_1()
                                    .w_full()
                                    .min_h(px(0.0))
                                    .relative()
                                    .child(render_canvas_grid(&theme))
                                    .child(
                                        div()
                                            .id("worksheet-scroll")
                                            .size_full()
                                            .overflow_y_scroll()
                                            .track_scroll(&self.scroll_handle)
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex_shrink_0()
                                                    .px(px(28.0))
                                                    .py(px(24.0))
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .gap(px(16.0))
                                                    .when(is_empty, |area| {
                                                        area.child(self.render_welcome(&theme, cx))
                                                    })
                                                    .children(cell_views)
                                                    .child(div().h(px(12.0)).flex_shrink_0()),
                                            ),
                                    ),
                            )
                            .child(self.render_bottom_bar(&theme, window, cx)),
                    ),
                AppPage::Graphing => self.render_graphing_page(&theme, cx),
                AppPage::Solvers => self.render_solvers_page(&theme, cx),
                AppPage::Proofs => self.render_proofs_page(&theme, cx),
            })
            .when_some(fs_overlay, |root, overlay| {
                root.child(self.render_fullscreen_plot_modal(&overlay, &theme, cx))
            })
            .when(self.courses_open, |root| {
                root.child(self.render_courses_modal(&theme, cx))
            })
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
    PlotExpr(SceneKind, String),
    OpenCourses,
    SaveWorksheet,
    OpenWorksheet,
    CopyLastExport(ExportFormat),
    ExportWorksheetFile(ExportFormat),
    ToggleLiveAi,
    ToggleAngle,
    ToggleDomain,
    CycleOutputFormat,
    SetTheme(ThemeSpec),
}

/// Paints a whisper-subtle notebook dot-grid (Defter) or ruled graph-paper grid (Gökyüzü/Prizma)
/// behind the scrollable worksheet stream with strict viewport clipping.
fn render_canvas_grid(theme: &Theme) -> impl IntoElement {
    let kind = theme.grid.kind;
    let spacing = f32::from(theme.grid.spacing_px).max(16.0);
    let is_dark = theme.mode.is_dark();
    let dot_alpha = if is_dark { 0.72 } else { 0.58 };
    let line_alpha = if is_dark { 0.42 } else { 0.36 };
    let color = to_gpui(theme.colors.canvas_grid.with_alpha(match kind {
        GridKind::Dot => dot_alpha,
        GridKind::Line => line_alpha,
    }));

    canvas(
        |bounds, _window, _cx| bounds,
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            if width <= 1.0 || height <= 1.0 {
                return;
            }
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let cols = ((width / spacing).ceil() as usize).min(240);
            let rows = ((height / spacing).ceil() as usize).min(160);

            window.with_content_mask(Some(ContentMask { bounds }), |window| match kind {
                GridKind::Dot => {
                    let dot_sz = 1.6_f32;
                    let half = dot_sz * 0.5;
                    let offset = spacing * 0.5;
                    for r in 0..=rows {
                        let py = y0 + offset + (r as f32) * spacing - half;
                        if py > y0 + height {
                            break;
                        }
                        for c_idx in 0..=cols {
                            let px_x = x0 + offset + (c_idx as f32) * spacing - half;
                            if px_x > x0 + width {
                                break;
                            }
                            window.paint_quad(PaintQuad {
                                bounds: Bounds::new(
                                    point(px(px_x), px(py)),
                                    size(px(dot_sz), px(dot_sz)),
                                ),
                                corner_radii: Corners::all(px(half)),
                                background: color.into(),
                                border_widths: gpui::Edges::default(),
                                border_color: gpui::transparent_black(),
                                border_style: gpui::BorderStyle::default(),
                            });
                        }
                    }
                }
                GridKind::Line => {
                    for c_idx in 1..=cols {
                        let px_x = x0 + (c_idx as f32) * spacing;
                        if px_x >= x0 + width {
                            break;
                        }
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(px_x), bounds.origin.y),
                                size(px(1.0), bounds.size.height),
                            ),
                            color,
                        ));
                    }
                    for r in 1..=rows {
                        let py = y0 + (r as f32) * spacing;
                        if py >= y0 + height {
                            break;
                        }
                        window.paint_quad(fill(
                            Bounds::new(
                                point(bounds.origin.x, px(py)),
                                size(bounds.size.width, px(1.0)),
                            ),
                            color,
                        ));
                    }
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn top_pill(
    id: &'static str,
    label: String,
    c: &mathrix_theme::ThemeColors,
) -> gpui::Stateful<gpui::Div> {
    let hover_border = to_gpui(c.primary.with_alpha(0.4));
    div()
        .id(id)
        .cursor_pointer()
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .bg(to_gpui(c.bg))
        .border_1()
        .border_color(to_gpui(c.border))
        .hover(move |s| s.border_color(hover_border))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(to_gpui(c.text))
        .child(label)
}

fn segment_item(
    label: impl Into<SharedString>,
    active: bool,
    c: &mathrix_theme::ThemeColors,
) -> gpui::Div {
    div()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .bg(to_gpui(if active { c.chip_primary_bg } else { c.bg }))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.0))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(to_gpui(if active { c.chip_primary_text } else { c.muted }))
        .child(label.into())
}

/// Domain toggle segment (`ℝ` / `ℂ`) rendered strictly in embedded `STIX Two Math` with equal
/// 30×24 px hit boxes and crisp high-contrast ink so both `ℝ` and `ℂ` sit dead-center on the
/// optical centerline of `Deg | Rad`.
fn math_segment_item(
    label: &'static str,
    active: bool,
    c: &mathrix_theme::ThemeColors,
) -> gpui::Div {
    div()
        .w(px(30.0))
        .h(px(24.0))
        .rounded(px(6.0))
        .bg(to_gpui(if active { c.chip_primary_bg } else { c.bg }))
        .flex()
        .items_center()
        .justify_center()
        .font_family(MATH_FONT_FAMILY)
        .text_size(px(16.0))
        .line_height(px(16.0))
        .text_color(to_gpui(if active { c.chip_primary_text } else { c.text }))
        .child(label)
}

/// Breaks ultra-long whitespace-free tokens (e.g. 200-digit exact factorials or giant expansions)
/// onto soft display lines of at most `max_chunk` characters so vertical scrollable wells never
/// clip digits horizontally (clipboard & canonical exports remain untouched).
fn wrap_long_unbroken_tokens(text: &str, max_chunk: usize) -> String {
    if max_chunk == 0 || text.len() <= max_chunk {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + text.len() / max_chunk + 4);
    let mut run = 0usize;
    for ch in text.chars() {
        if ch == '\n' {
            out.push('\n');
            run = 0;
        } else if ch.is_whitespace() {
            out.push(ch);
            run = 0;
        } else {
            if run >= max_chunk {
                out.push('\n');
                run = 0;
            }
            out.push(ch);
            run += 1;
        }
    }
    out
}

/// Renders a single-line UI label while switching strictly into embedded `STIX Two Math` for any
/// Blackboard Bold `ℝ` or `ℂ` symbols so `Inter` never triggers an OS font fallback.
fn render_inline_math_label(text: &str, math_size_px: f32) -> gpui::Div {
    if !text.contains('ℝ') && !text.contains('ℂ') {
        return div().child(text.to_owned());
    }
    let mut row = div().flex().items_center();
    let mut buf = String::new();
    for ch in text.chars() {
        if matches!(ch, 'ℝ' | 'ℂ') {
            if !buf.is_empty() {
                row = row.child(std::mem::take(&mut buf));
            }
            row = row.child(
                div()
                    .font_family(MATH_FONT_FAMILY)
                    .text_size(px(math_size_px))
                    .line_height(px(math_size_px))
                    .child(ch.to_string()),
            );
        } else {
            buf.push(ch);
        }
    }
    if !buf.is_empty() {
        row = row.child(buf);
    }
    row
}

const fn input_kind_label(kind: InputKind, is_tr: bool) -> &'static str {
    match (kind, is_tr) {
        (InputKind::Integer, true) => "Tam Sayı",
        (InputKind::Integer, false) => "Integer",
        (InputKind::Equation, true) => "Denklem",
        (InputKind::Equation, false) => "Equation",
        (InputKind::PolarCurve, true) => "Kutupsal Eğri",
        (InputKind::PolarCurve, false) => "Polar Curve",
        (InputKind::DerivativeCall, true) => "Türev",
        (InputKind::DerivativeCall, false) => "Derivative",
        (InputKind::DefiniteIntegral, true) => "İntegral",
        (InputKind::DefiniteIntegral, false) => "Integral",
        (InputKind::Ode, true) => "Diferansiyel Denklem",
        (InputKind::Ode, false) => "ODE",
        (InputKind::Point2D, true) => "2D Nokta",
        (InputKind::Point2D, false) => "2D Point",
        (InputKind::FunctionExpr, true) => "Fonksiyon",
        (InputKind::FunctionExpr, false) => "Function",
        (InputKind::ConstantExpr, true) => "İfade",
        (InputKind::ConstantExpr, false) => "Expression",
        (InputKind::Invalid, true) => "Girdi",
        (InputKind::Matrix, true) => "Matris",
        (InputKind::Matrix, false) => "Matrix",
        (InputKind::Invalid, false) => "Input",
    }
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
            | ChipAction::Solve { .. }
            | ChipAction::SolveOde
            | ChipAction::PolarSlope { .. }
            | ChipAction::PlotPolar2D { .. } => return primary.action.clone(),
            _ => {}
        }
    }
    ChipAction::Evaluate
}

fn build_plot_labels(locale: &UiLocale) -> PlotLabels {
    PlotLabels {
        title_2d: locale.get("plot.title_2d", "2D Plot").to_owned(),
        title_polar: locale.get("plot.title_polar", "Polar Plot").to_owned(),
        reset_label: locale.get("plot.reset_view", "Reset view").to_owned(),
        empty_label: locale
            .get("plot.no_plot", "Select a function or polar curve to plot")
            .to_owned(),
        hint_pan_zoom: locale
            .get("plot.controls_hint", "drag to pan · scroll to zoom")
            .to_owned(),
        unsupported_scene: locale
            .get("plot.unsupported_scene", "Unsupported plot scene type")
            .to_owned(),
    }
}

fn build_request_body(
    canonical: &str,
    action: &ChipAction,
    opts: EvalOpts,
    stub_msg: &str,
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
        ChipAction::Integrate { var } => Ok(RequestBody::Eval {
            input: format!("integrate({canonical}, {var})"),
            opts,
        }),
        ChipAction::Solve { var } => Ok(RequestBody::Solve {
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
        ChipAction::Limit { var } => Ok(RequestBody::Eval {
            input: format!("limit({canonical}, {var}, 0)"),
            opts,
        }),
        ChipAction::IsPrime => Ok(RequestBody::Eval {
            input: format!("isprime({canonical})"),
            opts,
        }),
        ChipAction::PrimeFactors => Ok(RequestBody::Eval {
            input: format!("factor({canonical})"),
            opts,
        }),
        ChipAction::Totient => Ok(RequestBody::Eval {
            input: format!("totient({canonical})"),
            opts,
        }),
        ChipAction::Divisors => Ok(RequestBody::Eval {
            input: format!("divisors({canonical})"),
            opts,
        }),
        ChipAction::Det => Ok(RequestBody::Eval {
            input: format!("det({canonical})"),
            opts,
        }),
        ChipAction::MatInv => Ok(RequestBody::Eval {
            input: format!("inv({canonical})"),
            opts,
        }),
        ChipAction::Rref => Ok(RequestBody::Eval {
            input: format!("rref({canonical})"),
            opts,
        }),
        ChipAction::Eig => Ok(RequestBody::Eval {
            input: format!("eig({canonical})"),
            opts,
        }),
        ChipAction::SolveOde => Ok(RequestBody::Eval {
            input: format!("dsolve({canonical}, y, x)"),
            opts,
        }),
        _ => Err(stub_msg.to_owned()),
    }
}

fn extract_solver_root_markers(cell: &WorksheetCell) -> Vec<RootMarker> {
    const SUBS: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];
    let Some(sol) = cell.solutions.iter().rev().find_map(|s| {
        s.result
            .as_ref()
            .ok()
            .and_then(|dto| dto.solve.as_ref())
            .filter(|sd| sd.kind == SolutionSetKindDto::Finite)
    }) else {
        return Vec::new();
    };
    let var_name = match &cell.last_action {
        Some(ChipAction::Solve { var }) if !var.is_empty() => var.as_str(),
        _ => cell
            .classification
            .primary
            .as_ref()
            .and_then(|p| match &p.action {
                ChipAction::Solve { var } => Some(var.as_str()),
                _ => None,
            })
            .unwrap_or("x"),
    };
    sol.solutions_decimal
        .iter()
        .enumerate()
        .filter_map(|(i, dec_opt)| {
            let x = dec_opt.as_deref()?.parse::<f64>().ok()?;
            if !x.is_finite() {
                return None;
            }
            let sub: String = (i + 1)
                .to_string()
                .chars()
                .map(|ch| ch.to_digit(10).map_or(ch, |d| SUBS[d as usize]))
                .collect();
            let sym = sol
                .solutions_unicode
                .get(i)
                .or_else(|| sol.solutions_code.get(i))
                .cloned()
                .unwrap_or_else(|| format!("{x:.4}"));
            Some(RootMarker {
                label: format!("{var_name}{sub} = {sym}"),
                x,
            })
        })
        .collect()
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
pub(crate) fn normalize_input_to_dot(input: &str, mark: DecimalMark) -> String {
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
        // Turkish `Auto (,)` mode MUST parse all multi-argument keypad templates cleanly into 2D MathBoxes!
        for tpl in [
            "integrate(□, x)",
            "integrate(□, x, □, □)",
            "limit(□, x, □)",
            "limit(□, x, □, \"+\")",
            "limit(□, x, □, \"-\")",
            "[[□, □], [□, □]]",
            "[[□, □, □], [□, □, □], [□, □, □]]",
            "diff(□, x)",
            "comb(□, □)",
            "1,5 + integrate(cos(x), x)",
        ] {
            let norm = normalize_input_to_dot(tpl, DecimalMark::Comma);
            assert_eq!(
                norm.len(),
                tpl.len(),
                "byte offsets must stay 1-to-1 for {tpl}"
            );
            let parsed = parse(&norm, &ParseConfig::default());
            assert!(
                !parsed.ast.has_errors(),
                "Turkish Comma-mode preview failed to parse keypad template `{tpl}` (norm: `{norm}`)"
            );
            let dnode = surface_ast_to_dnode(&parsed.ast);
            let mbox =
                layout_dnode_with_role(&dnode, 22.0, &MathMetrics::stix_two_math(), ColorRole::Ink);
            assert!(
                mbox.width > 0.0 && mbox.height() > 0.0,
                "empty 2D box for {tpl}"
            );
        }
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

    #[test]
    fn graph_studio_state_manages_multi_curve_dedup_visibility_and_removal() {
        let mut studio = GraphStudioState::new();
        let id1 = studio.add_or_activate("sin(x)", SceneKind::Curve2D, Vec::new());
        let id2 = studio.add_or_activate("r = 1 + cos(theta)", SceneKind::Polar2D, Vec::new());
        assert_eq!(studio.curves.len(), 2);
        assert_ne!(id1, id2);
        assert_eq!(studio.curves[0].color_index, 0);
        assert_eq!(studio.curves[1].color_index, 1);

        // Toggle visibility off, then re-activating from Worksheet turns it back on without duplicating.
        studio.toggle_visible(id1);
        assert!(!studio.curves[0].visible);
        let id1_again = studio.add_or_activate("sin(x)", SceneKind::Curve2D, Vec::new());
        assert_eq!(id1, id1_again);
        assert_eq!(studio.curves.len(), 2);
        assert!(studio.curves[0].visible);

        // Remove curve
        studio.remove(id2);
        assert_eq!(studio.curves.len(), 1);
        assert_eq!(studio.curves[0].id, id1);
    }

    #[test]
    fn qa_view_parser_and_adaptive_graph_modes_work() {
        assert_eq!(QaView::parse("welcome"), Some(QaView::Welcome));
        assert_eq!(QaView::parse("worksheet"), Some(QaView::Worksheet));
        assert_eq!(QaView::parse("keypad"), Some(QaView::Keypad));
        assert_eq!(QaView::parse("ctrl_k"), Some(QaView::CtrlK));
        assert_eq!(QaView::parse("ctrl_d"), Some(QaView::CtrlD));
        assert_eq!(QaView::parse("graphing_2d"), Some(QaView::Graphing2d));
        assert_eq!(QaView::parse("graphing_3d"), Some(QaView::Graphing3d));
        assert_eq!(QaView::parse("graphing_field"), Some(QaView::GraphingField));
        assert_eq!(
            QaView::parse("graphing_complex"),
            Some(QaView::GraphingComplex)
        );
        assert_eq!(
            QaView::parse("solvers_triangle"),
            Some(QaView::SolversTriangle)
        );
        assert_eq!(QaView::parse("solvers_matrix"), Some(QaView::SolversMatrix));
        assert_eq!(
            QaView::parse("proofs_topology"),
            Some(QaView::ProofsTopology)
        );
        assert_eq!(QaView::parse("proofs_verdict"), Some(QaView::ProofsVerdict));
        assert_eq!(QaView::parse("unknown"), None);

        assert_eq!(GraphMode::Plot2D.sidebar_title(3, false), "Curves (3)");
        assert_eq!(
            GraphMode::Plot3D.sidebar_title(3, false),
            "3D Surfaces & Curves"
        );
        assert_eq!(
            GraphMode::Plot2D.input_placeholder(false),
            "sin(x) or r = 1+cos(θ)"
        );
        assert_eq!(GraphMode::Plot3D.input_placeholder(false), "x^2 - y^2");
        assert_eq!(GraphMode::Field.input_placeholder(false), "[y, -sin(x)]");
        assert_eq!(
            GraphMode::Complex.input_placeholder(false),
            "(z^2 - 1)/(z^2 + 1)"
        );

        let big_int = "9".repeat(160);
        let wrapped = wrap_long_unbroken_tokens(&big_int, 72);
        let lines: Vec<&str> = wrapped.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].len(), 72);
        assert_eq!(lines[1].len(), 72);
        assert_eq!(lines[2].len(), 16);
    }
}
