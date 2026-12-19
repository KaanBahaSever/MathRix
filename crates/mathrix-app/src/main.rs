#![forbid(unsafe_code)]

//! MathRix 120 FPS GPUI Desktop Workstation (`mathrix-app`, Sprint 2).
//!
//! Architecture invariants:
//! - `#[global_allocator]` delegates to [`mathrix_worker::os::alloc::CountingAlloc`] (dormant
//!   in desktop GUI mode; strictly enforced in `worker --stdio` subprocess mode).
//! - Handles hidden `mathrix-app worker --stdio` before initializing GPUI so `Supervisor::start`
//!   can spawn `current_exe() worker --stdio` cleanly without path fragility on Windows/macOS/Linux.

mod courses;
mod i18n;
mod icons;
mod input;
mod persistence;
mod prefs;
mod proofs_ui;
mod reference;
mod solvers_ui;
mod theme_adapter;
mod worker_bridge;
mod workspace;

use std::borrow::Cow;
use std::process::ExitCode;

use gpui::{
    App, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use gpui_platform::application;

use crate::input::bind_input_keys;
use crate::theme_adapter::AppTheme;
use crate::workspace::{MathrixWorkspace, QaView, bind_workspace_keys};

#[global_allocator]
static GLOBAL_ALLOC: mathrix_worker::os::alloc::CountingAlloc =
    mathrix_worker::os::alloc::CountingAlloc;

#[derive(Copy, Clone, Debug)]
struct QaLaunchOpts {
    view: QaView,
    dark: bool,
    force_en: bool,
}

fn parse_launch_args(args: &[String]) -> (Option<std::path::PathBuf>, Option<QaLaunchOpts>) {
    let mut initial_file: Option<std::path::PathBuf> = None;
    let mut qa_view: Option<QaView> = None;
    let mut qa_dark = false;
    let mut qa_en = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--qa-view" => {
                if let Some(val) = args.get(i + 1) {
                    qa_view = QaView::parse(val);
                    i += 2;
                    continue;
                }
            }
            "--qa-dark" => {
                qa_dark = true;
            }
            "--qa-en" => {
                qa_en = true;
            }
            arg if !arg.starts_with('-') && initial_file.is_none() => {
                initial_file = Some(std::path::PathBuf::from(arg));
            }
            _ => {}
        }
        i += 1;
    }

    let qa_opts = qa_view.map(|view| QaLaunchOpts {
        view,
        dark: qa_dark,
        force_en: qa_en,
    });
    (initial_file, qa_opts)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "worker") {
        return run_worker_mode(&args);
    }

    let (initial_file, qa_opts) = parse_launch_args(&args);

    application()
        .with_assets(icons::EmbeddedAssets)
        .run(move |cx: &mut App| {
            // Register official embedded SIL OFL-1.1 fonts (Inter, STIX Two Math, JetBrains Mono)
            // so UI, 2D formulas, ℝ/ℂ badges, and code inputs render identically across OSes.
            let _ = cx.text_system().add_fonts(vec![
                Cow::Borrowed(
                    include_bytes!("../../../assets/fonts/Inter-Variable.ttf").as_slice(),
                ),
                Cow::Borrowed(
                    include_bytes!("../../../assets/fonts/STIXTwoMath-Regular.otf").as_slice(),
                ),
                Cow::Borrowed(
                    include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf").as_slice(),
                ),
            ]);
            cx.set_global(AppTheme::default_theme());
            bind_input_keys(cx);
            bind_workspace_keys(cx);

            let bounds = Bounds::centered(None, size(px(1360.0), px(860.0)), cx);
            let file_for_window = initial_file.clone();
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("MathRix".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| {
                        let mut ws = MathrixWorkspace::new(window, cx);
                        if let Some(qa) = qa_opts {
                            ws.apply_qa_view(qa.view, qa.dark, qa.force_en, window, cx);
                        } else if let Some(path) = file_for_window {
                            ws.open_worksheet_path(&path, cx);
                        }
                        ws
                    })
                },
            );

            cx.spawn(async move |cx| {
                if let Ok(window) = opening.await {
                    cx.update(|cx| {
                        let _ = window.update(cx, |view, window, cx| {
                            let focus = view.input_entity().focus_handle(cx);
                            window.focus(&focus, cx);
                            cx.activate(true);
                        });
                    });
                }
            })
            .detach();
        });

    ExitCode::SUCCESS
}

fn run_worker_mode(args: &[String]) -> ExitCode {
    let mut mem_mib: u64 = 2048;
    let mut i = 2;
    while i < args.len() {
        if (args[i] == "--mem" || args[i] == "--mem-limit-mb")
            && let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok())
        {
            mem_mib = v;
            i += 2;
            continue;
        }
        i += 1;
    }
    if mem_mib > 0 {
        let limit = usize::try_from(mem_mib.saturating_mul(1024 * 1024)).unwrap_or(usize::MAX);
        mathrix_worker::os::alloc::enable_worker_memory_limit(limit);
    }
    match mathrix_worker::run_stdio_worker() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("worker error: {e}");
            ExitCode::from(4)
        }
    }
}
