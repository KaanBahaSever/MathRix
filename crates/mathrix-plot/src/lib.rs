#![forbid(unsafe_code)]

//! Reusable 120 FPS GPUI 2D Cartesian and `Polar2D` plotting view (`MIT OR Apache-2.0`).
//!
//! Powered by `mathrix-eval-vm` (interval-guarded pole/asymptote splitting + bisection roots) and
//! `mathrix-theme` (Okabe-Ito colorblind-safe series palettes).

pub mod rich_scenes;
pub mod view;
pub mod viewport;

pub use rich_scenes::{OrbitCamera, RichSceneData, compile_rich_scene, paint_rich_scene};
pub use view::{
    PlotLabels, PlotSeriesSpec, PlotView, PlotViewEvent, RootMarker, SampledScene,
    SampledSeriesEntry, compile_plot_program, sample_plot_config, sample_series_headless,
};
pub use viewport::{
    POLAR_SPOKE_DEGREES, PlotViewport, clip_segment_rect, format_tick_label, nice_ticks,
    polar_radii,
};
