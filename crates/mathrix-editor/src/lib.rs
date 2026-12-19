#![forbid(unsafe_code)]

//! 120 FPS GPUI 2D mathematical typography renderer (`MathView`) and future interactive 2D
//! formula editor (`MathEditor`, Sprint 5) for MathRix (`GPL-3.0-or-later`).
//!
//! Architecture invariants (`02-ui-and-2d-editor.md` §3, ADR-0002):
//! - Layout is computed exclusively by the MIT-licensed [`mathrix_mathlayout`] engine into
//!   theme-independent [`mathrix_mathlayout::MathBox`] display lists.
//! - [`MathView`] and [`MathViewCache`] cache `Arc<MathBox>` across theme switches so switching
//!   between any of the 6 `mathrix-theme` palettes triggers **zero relayout**.
//! - Zero `unsafe` code (`#![forbid(unsafe_code)]`).

pub mod math_view;

pub use math_view::{
    MATH_FONT_FAMILY, MathView, MathViewCache, paint_math_box, paint_math_box_interactive,
    parse_code_to_dnode, render_math_box, resolve_color_role, surface_ast_to_dnode,
    theme_to_raster_palette,
};
