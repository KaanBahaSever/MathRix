//! Theme-independent 2D mathematical box model and flat display list (ADR-0002, §3.3).
//!
//! [`MathBox`] contains **zero** concrete color values (only semantic [`ColorRole`] tags) and
//! **zero** GPUI dependencies, so theme switches require zero relayout and downstream crates
//! (such as SVG export or external GPU plotters) can reuse the exact same layout output.

/// Semantic color role resolved by the active renderer (`MathView`, SVG exporter, etc.).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorRole {
    /// Primary mathematical ink (default expression color).
    #[default]
    Ink,
    /// Exact symbolic result highlight.
    Exact,
    /// Approximate decimal / secondary numeric tone.
    Approx,
    /// Operators, relations, delimiters, and structural bars (`+`, `−`, `=`, fraction bars).
    Operator,
    /// Muted labels, subtle punctuation, or auxiliary markers.
    Muted,
    /// Accent highlight (selected/primary elements or error callouts).
    Accent,
}

/// Typographic font style for a [`LayoutItem::GlyphRun`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontStyle {
    /// Upright roman (digits, named functions `sin`, `cos`, `ln`, operators, punctuation).
    #[default]
    Roman,
    /// Mathematical italic (variables `x`, `y`, `a`, `b`, `θ`, symbolic identifiers).
    Italic,
    /// Bold emphasis (reserved for vectors/sets/headings).
    Bold,
}

/// Kind of vertically stretchy delimiter painted by [`LayoutItem::StretchyDelim`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum DelimKind {
    /// Left parenthesis `(`.
    LParen,
    /// Right parenthesis `)`.
    RParen,
    /// Vertical bar `|` (used for absolute value `|x|`).
    Pipe,
    /// Left square bracket `[`.
    LBracket,
    /// Right square bracket `]`.
    RBracket,
    /// Left curly brace `{`.
    LBrace,
    /// Right curly brace `}`.
    RBrace,
}

/// `TeX` mathematical typography style controlling script and fraction downsizing.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathStyle {
    /// Full display math (top-level cards and live preview).
    #[default]
    Display,
    /// Inline text style (first-level fraction numerator/denominator).
    Text,
    /// First-level superscript/subscript or nested fraction.
    Script,
    /// Deepest nested superscript/subscript (floor of scaling).
    ScriptScript,
}

impl MathStyle {
    /// Style used for fraction numerator and denominator (`Display → Text → Script → ScriptScript`).
    #[inline]
    pub const fn fraction_child(self) -> Self {
        match self {
            Self::Display => Self::Text,
            Self::Text => Self::Script,
            Self::Script | Self::ScriptScript => Self::ScriptScript,
        }
    }

    /// Style used for superscripts and subscripts (`Display/Text → Script → ScriptScript`).
    #[inline]
    pub const fn script_child(self) -> Self {
        match self {
            Self::Display | Self::Text => Self::Script,
            Self::Script | Self::ScriptScript => Self::ScriptScript,
        }
    }

    /// Scale multiplier relative to the root display font size.
    #[inline]
    pub const fn scale(self, script_scale: f32, script_script_scale: f32) -> f32 {
        match self {
            Self::Display => 1.0,
            Self::Text => 0.92,
            Self::Script => script_scale,
            Self::ScriptScript => script_script_scale,
        }
    }
}

/// A single painted primitive inside a [`MathBox`].
///
/// All coordinates `(x, y)` are in pixels relative to the enclosing [`MathBox`]'s top-left corner
/// `(0.0, 0.0)`, with `y` increasing downward and the box's baseline at `y = box.ascent`.
#[derive(Clone, Debug, PartialEq)]
pub enum LayoutItem {
    /// Shaped text fragment whose baseline sits at `(x, y)` (top-left of text run is approximately
    /// `(x, y - ascent_of_run)`).
    GlyphRun {
        /// Left x-coordinate (pixels from box left).
        x: f32,
        /// Baseline y-coordinate (pixels from box top).
        y: f32,
        /// Estimated horizontal advance width (pixels).
        width: f32,
        /// Effective font size (pixels).
        font_size: f32,
        /// Upright roman, italic, or bold style.
        style: FontStyle,
        /// Theme-independent semantic color role.
        role: ColorRole,
        /// UTF-8 text to paint (single variable, grouped integer, operator, or named function).
        text: String,
        /// Optional UTF-8 byte range `(start, end)` in the source expression for interactive 2D
        /// cursor/selection mapping.
        span: Option<(usize, usize)>,
    },
    /// Filled axis-aligned horizontal or vertical rule (fraction vinculum, radical overbar).
    RuleRect {
        /// Left x-coordinate (pixels).
        x: f32,
        /// Top y-coordinate (pixels).
        y: f32,
        /// Rule width (pixels).
        width: f32,
        /// Rule thickness/height (pixels).
        height: f32,
        /// Semantic color role.
        role: ColorRole,
    },
    /// Vector polyline for the radical hook/check (`√`) and optional connecting top overbar.
    RadicalPath {
        /// Ordered polyline vertices `[x, y]` in box-local pixel coordinates.
        points: Vec<[f32; 2]>,
        /// Stroke width (pixels).
        stroke_width: f32,
        /// Exact layout font size (pixels) used for OpenType `MATH` glyph variant/assembly selection.
        font_size: f32,
        /// Semantic color role.
        role: ColorRole,
    },
    /// Smooth vector polyline for a tall publication-grade integral sign (`∫`).
    IntegralPath {
        /// Ordered polyline vertices `[x, y]` tracing the top hook, stem, and bottom hook.
        points: Vec<[f32; 2]>,
        /// Stroke width (pixels).
        stroke_width: f32,
        /// Exact layout font size (pixels) used for OpenType `MATH` glyph variant/assembly selection.
        font_size: f32,
        /// Semantic color role (neutral operator ink).
        role: ColorRole,
    },
    /// Vertically stretched delimiter (`(`, `)`, `|`, `[`, `]`) spanning `[y, y + height]`.
    StretchyDelim {
        /// Delimiter shape.
        kind: DelimKind,
        /// Left x-coordinate of the delimiter bounding box (pixels).
        x: f32,
        /// Top y-coordinate of the delimiter bounding box (pixels).
        y: f32,
        /// Horizontal advance width of the delimiter bounding box (pixels).
        width: f32,
        /// Full vertical span of the delimiter (pixels).
        height: f32,
        /// Stroke thickness (pixels).
        stroke_width: f32,
        /// Exact layout font size (pixels) used for OpenType `MATH` glyph variant/assembly selection.
        font_size: f32,
        /// Semantic color role.
        role: ColorRole,
    },
    /// Interactive fillable template placeholder box (`□`) painted with subtle accented border.
    SlotBox {
        /// Left x-coordinate (pixels).
        x: f32,
        /// Top y-coordinate (pixels).
        y: f32,
        /// Box width (pixels).
        width: f32,
        /// Box height (pixels).
        height: f32,
        /// Border stroke thickness (pixels).
        stroke_width: f32,
        /// Semantic color role.
        role: ColorRole,
        /// Optional UTF-8 byte range `(start, end)` of this `□` slot in the source expression.
        span: Option<(usize, usize)>,
    },
}

impl LayoutItem {
    /// Translates this item's coordinates by `(dx, dy)`.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        match self {
            Self::GlyphRun { x, y, .. }
            | Self::RuleRect { x, y, .. }
            | Self::StretchyDelim { x, y, .. }
            | Self::SlotBox { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Self::RadicalPath { points, .. } | Self::IntegralPath { points, .. } => {
                for pt in points {
                    pt[0] += dx;
                    pt[1] += dy;
                }
            }
        }
    }

    /// Returns an approximate `[x_min, y_min, x_max, y_max]` bounding rectangle for hit testing.
    pub fn bounds(&self) -> [f32; 4] {
        match self {
            Self::GlyphRun {
                x,
                y,
                width,
                font_size,
                ..
            } => [
                *x,
                *y - *font_size * 0.78,
                *x + *width,
                *y + *font_size * 0.24,
            ],
            Self::RuleRect {
                x,
                y,
                width,
                height,
                ..
            }
            | Self::StretchyDelim {
                x,
                y,
                width,
                height,
                ..
            }
            | Self::SlotBox {
                x,
                y,
                width,
                height,
                ..
            } => [*x, *y, *x + *width, *y + *height],
            Self::RadicalPath { points, .. } | Self::IntegralPath { points, .. } => {
                let mut x_lo = f32::INFINITY;
                let mut y_lo = f32::INFINITY;
                let mut x_hi = f32::NEG_INFINITY;
                let mut y_hi = f32::NEG_INFINITY;
                for &[px, py] in points {
                    x_lo = x_lo.min(px);
                    y_lo = y_lo.min(py);
                    x_hi = x_hi.max(px);
                    y_hi = y_hi.max(py);
                }
                if x_lo.is_finite() {
                    [x_lo, y_lo, x_hi, y_hi]
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                }
            }
        }
    }
}

/// Complete laid-out 2D mathematical expression box ready for immediate painting.
///
/// Coordinate invariants:
/// - `width >= 0.0`, `ascent >= 0.0`, `descent >= 0.0`, all strictly finite.
/// - Total box height is [`Self::height`] `= ascent + descent`.
/// - The box's mathematical baseline sits at `y = ascent`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MathBox {
    /// Total horizontal width (pixels).
    pub width: f32,
    /// Height above the baseline (pixels).
    pub ascent: f32,
    /// Depth below the baseline (pixels).
    pub descent: f32,
    /// Flat list of painted primitives in back-to-front order.
    pub items: Vec<LayoutItem>,
}

impl MathBox {
    /// Total vertical height `ascent + descent` (pixels).
    #[inline]
    pub fn height(&self) -> f32 {
        self.ascent + self.descent
    }

    /// Empty zero-sized box.
    pub const fn empty() -> Self {
        Self {
            width: 0.0,
            ascent: 0.0,
            descent: 0.0,
            items: Vec::new(),
        }
    }

    /// Returns `true` if every metric and primitive coordinate is finite and non-negative where
    /// required.
    pub fn is_geometrically_valid(&self) -> bool {
        if !self.width.is_finite()
            || !self.ascent.is_finite()
            || !self.descent.is_finite()
            || self.width < 0.0
            || self.ascent < 0.0
            || self.descent < 0.0
        {
            return false;
        }
        for item in &self.items {
            match item {
                LayoutItem::GlyphRun {
                    x,
                    y,
                    width,
                    font_size,
                    ..
                } => {
                    if !x.is_finite()
                        || !y.is_finite()
                        || !width.is_finite()
                        || !font_size.is_finite()
                        || *width < 0.0
                        || *font_size <= 0.0
                    {
                        return false;
                    }
                }
                LayoutItem::RuleRect {
                    x,
                    y,
                    width,
                    height,
                    ..
                } => {
                    if !x.is_finite()
                        || !y.is_finite()
                        || !width.is_finite()
                        || !height.is_finite()
                        || *width < 0.0
                        || *height <= 0.0
                    {
                        return false;
                    }
                }
                LayoutItem::RadicalPath {
                    points,
                    stroke_width,
                    ..
                }
                | LayoutItem::IntegralPath {
                    points,
                    stroke_width,
                    ..
                } => {
                    if !stroke_width.is_finite() || *stroke_width <= 0.0 || points.len() < 2 {
                        return false;
                    }
                    for &[px, py] in points {
                        if !px.is_finite() || !py.is_finite() {
                            return false;
                        }
                    }
                }
                LayoutItem::StretchyDelim {
                    x,
                    y,
                    width,
                    height,
                    stroke_width,
                    ..
                }
                | LayoutItem::SlotBox {
                    x,
                    y,
                    width,
                    height,
                    stroke_width,
                    ..
                } => {
                    if !x.is_finite()
                        || !y.is_finite()
                        || !width.is_finite()
                        || !height.is_finite()
                        || !stroke_width.is_finite()
                        || *width <= 0.0
                        || *height <= 0.0
                        || *stroke_width <= 0.0
                    {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// Composes a horizontal row of baseline-aligned boxes with zero gap between elements.
pub(crate) fn hbox(children: Vec<MathBox>) -> MathBox {
    if children.is_empty() {
        return MathBox::empty();
    }
    let ascent = children.iter().map(|c| c.ascent).fold(0.0_f32, f32::max);
    let descent = children.iter().map(|c| c.descent).fold(0.0_f32, f32::max);
    let total_items: usize = children.iter().map(|c| c.items.len()).sum();

    let mut items = Vec::with_capacity(total_items);
    let mut cursor_x = 0.0_f32;
    for child in children {
        let dy = ascent - child.ascent;
        for mut item in child.items {
            item.translate(cursor_x, dy);
            items.push(item);
        }
        cursor_x += child.width;
    }

    MathBox {
        width: cursor_x,
        ascent,
        descent,
        items,
    }
}

/// Returns a pure horizontal spacing box of width `space_px`.
#[inline]
pub(crate) fn kern(space_px: f32) -> MathBox {
    MathBox {
        width: space_px.max(0.0),
        ascent: 0.0,
        descent: 0.0,
        items: Vec::new(),
    }
}
