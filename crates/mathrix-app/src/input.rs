//! Native GPUI expression input field implementing `EntityInputHandler` for full IME,
//! dead-key (Turkish Q `^`), selection, clipboard, `Enter` submit, and `Esc` cancel support.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative,
    size,
};
use mathrix_editor::{paint_math_box_interactive, surface_ast_to_dnode};
use mathrix_ir::{DNode, SNodeKind, SurfaceAst};
use mathrix_mathlayout::{
    ColorRole, LayoutItem, MathBox, MathMetrics, attach_source_spans, layout_dnode_with_role,
};
use mathrix_syntax::{DecimalMark, ParseConfig, parse};
use mathrix_theme::Theme;

actions!(
    mathrix_input,
    [
        InputBackspace,
        InputDelete,
        InputLeft,
        InputRight,
        InputSelectLeft,
        InputSelectRight,
        InputSelectAll,
        InputHome,
        InputEnd,
        InputPaste,
        InputCut,
        InputCopy,
        InputSubmit,
        InputCancel,
        InputNextSlot,
        InputPrevSlot,
    ]
);

/// Fillable template placeholder glyph (`□`, U+25A1) navigated via `Tab` / `Shift+Tab`.
pub(crate) const SLOT_PLACEHOLDER: &str = "\u{25A1}";

/// Registers all keyboard shortcuts for [`ExprInput`] (`Enter`, `Esc`, `Tab`, arrows, clipboard).
pub(crate) fn bind_input_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", InputBackspace, Some("MathrixInput")),
        KeyBinding::new("delete", InputDelete, Some("MathrixInput")),
        KeyBinding::new("left", InputLeft, Some("MathrixInput")),
        KeyBinding::new("right", InputRight, Some("MathrixInput")),
        KeyBinding::new("shift-left", InputSelectLeft, Some("MathrixInput")),
        KeyBinding::new("shift-right", InputSelectRight, Some("MathrixInput")),
        KeyBinding::new("home", InputHome, Some("MathrixInput")),
        KeyBinding::new("end", InputEnd, Some("MathrixInput")),
        KeyBinding::new("tab", InputNextSlot, Some("MathrixInput")),
        KeyBinding::new("shift-tab", InputPrevSlot, Some("MathrixInput")),
        KeyBinding::new("enter", InputSubmit, Some("MathrixInput")),
        KeyBinding::new("escape", InputCancel, Some("MathrixInput")),
        KeyBinding::new("ctrl-a", InputSelectAll, Some("MathrixInput")),
        KeyBinding::new("ctrl-v", InputPaste, Some("MathrixInput")),
        KeyBinding::new("ctrl-c", InputCopy, Some("MathrixInput")),
        KeyBinding::new("ctrl-x", InputCut, Some("MathrixInput")),
        KeyBinding::new("cmd-a", InputSelectAll, Some("MathrixInput")),
        KeyBinding::new("cmd-v", InputPaste, Some("MathrixInput")),
        KeyBinding::new("cmd-c", InputCopy, Some("MathrixInput")),
        KeyBinding::new("cmd-x", InputCut, Some("MathrixInput")),
    ]);
}

/// Events emitted by [`ExprInput`] to the parent workspace view.
#[derive(Clone, Debug)]
pub(crate) enum InputEvent {
    /// User pressed `Enter` with the trimmed expression text.
    Submit(String),
    /// User pressed `Esc` (cancel running job or close modal).
    Cancel,
    /// Expression text changed.
    Changed(String),
}

/// Visual palette passed from the active theme into [`ExprInput`].
#[derive(Copy, Clone, Debug)]
pub(crate) struct InputPalette {
    pub(crate) bg: Hsla,
    pub(crate) border: Hsla,
    pub(crate) border_focused: Hsla,
    pub(crate) text: Hsla,
    pub(crate) placeholder: Hsla,
    pub(crate) caret: Hsla,
    pub(crate) selection: Hsla,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum InputChrome {
    #[default]
    Bordered,
    Borderless,
}

/// A visual `□` slot rendered inside a 2D [`MathBox`], mapped back to `ExprInput::content`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VisualSlot {
    /// UTF-8 byte range in the original buffer (`start..end` for real `□`, `pos..pos` for ghost `□`).
    pub(crate) orig_range: Range<usize>,
    /// `true` when this `□` was synthetically inserted by tolerant 2D repair (not stored in buffer).
    pub(crate) is_ghost: bool,
}

/// Output of [`parse_tolerant_for_2d`]: a valid [`SurfaceAst`] for 2D layout plus an exact
/// byte-offset map back into the untouched user input buffer.
pub(crate) struct Tolerant2dParse {
    pub(crate) ast: SurfaceAst,
    /// `repaired_to_orig[b]` maps byte `b` in the repaired string (`0..=repaired_len`) to the
    /// corresponding UTF-8 character boundary in the original input.
    pub(crate) repaired_to_orig: Vec<usize>,
    /// All `□` occurrences in source order of the repaired string (both real and ghost slots).
    pub(crate) slots: Vec<VisualSlot>,
}

/// Single-line IME-capable mathematical expression input widget supporting live in-place 2D
/// mathematical typography rendering (`2D` mode) with tolerant mid-typing repair, smart
/// auto-closing parentheses, and empty-slot `Backspace` protection.
#[derive(Debug)]
pub(crate) struct ExprInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    palette: InputPalette,
    math_2d_mode: bool,
    theme: Theme,
    decimal_mark: DecimalMark,
    cached_2d_key: Option<(String, DecimalMark)>,
    cached_2d_box: Option<Arc<MathBox>>,
    cached_visual_slots: Vec<VisualSlot>,
    last_math_origin: Option<Point<Pixels>>,
    scroll_x: f32,
    text_size_px: f32,
    chrome: InputChrome,
}

impl EventEmitter<InputEvent> for ExprInput {}

impl ExprInput {
    /// Creates a new expression input initialized with `placeholder` and `palette`.
    pub(crate) fn new(
        placeholder: impl Into<SharedString>,
        palette: InputPalette,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: SharedString::default(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            palette,
            math_2d_mode: false,
            theme: Theme::default_theme(),
            decimal_mark: DecimalMark::Dot,
            cached_2d_key: None,
            cached_2d_box: None,
            cached_visual_slots: Vec::new(),
            last_math_origin: None,
            scroll_x: 0.0,
            text_size_px: 14.0,
            chrome: InputChrome::Bordered,
        }
    }

    /// Sets whether the input renders without its own outer border/background (used when embedded
    /// inside the unified single-box worksheet composer card).
    pub(crate) fn set_borderless(&mut self, borderless: bool, cx: &mut Context<'_, Self>) {
        let next = if borderless {
            InputChrome::Borderless
        } else {
            InputChrome::Bordered
        };
        if self.chrome != next {
            self.chrome = next;
            cx.notify();
        }
    }

    /// Sets the single-line text/placeholder font size in pixels (e.g. `12.5` for compact sidebars).
    pub(crate) fn set_text_size(&mut self, size_px: f32, cx: &mut Context<'_, Self>) {
        if size_px.is_finite() && size_px >= 10.0 {
            self.text_size_px = size_px;
            cx.notify();
        }
    }

    /// Toggles live in-place 2D mathematical rendering inside this input box.
    pub(crate) fn set_math_2d_mode(&mut self, enabled: bool, cx: &mut Context<'_, Self>) {
        if self.math_2d_mode != enabled {
            self.math_2d_mode = enabled;
            if !enabled {
                self.last_math_origin = None;
            }
            cx.notify();
        }
    }

    /// Returns `true` when in-place 2D math rendering is enabled.
    #[allow(dead_code)]
    pub(crate) const fn is_math_2d_mode(&self) -> bool {
        self.math_2d_mode
    }

    /// Syncs the active [`Theme`] and [`DecimalMark`] used for in-place 2D math layout.
    pub(crate) fn set_math_context(
        &mut self,
        theme: Theme,
        decimal_mark: DecimalMark,
        cx: &mut Context<'_, Self>,
    ) {
        let mark_changed = self.decimal_mark != decimal_mark;
        self.theme = theme;
        self.decimal_mark = decimal_mark;
        if mark_changed {
            self.cached_2d_key = None;
            self.cached_2d_box = None;
            self.cached_visual_slots.clear();
        }
        cx.notify();
    }

    /// Recomputes (or fetches from cache) the live 2D [`MathBox`] for `self.content`.
    /// Uses tolerant mid-typing repair so incomplete integrals, matrices, parens, and dangling
    /// binary operators stay in crisp `23 px` `STIX Two Math` 2D without ever flashing back to
    /// raw code. Falls back cleanly to plain text only when input is empty, overlong, mid-IME
    /// composition, or completely unparseable.
    fn ensure_2d_cache(&mut self) -> Option<Arc<MathBox>> {
        if !self.math_2d_mode
            || self.content.trim().is_empty()
            || self.content.len() > 400
            || self.marked_range.is_some()
        {
            return None;
        }
        if let Some((cached_src, cached_mark)) = &self.cached_2d_key
            && cached_src == self.content.as_ref()
            && *cached_mark == self.decimal_mark
        {
            return self.cached_2d_box.clone();
        }

        let (mbox, visual_slots) = match build_2d_math_box(self.content.as_ref(), self.decimal_mark)
        {
            Some((boxed, slots)) => (Some(boxed), slots),
            None => (None, Vec::new()),
        };

        self.cached_2d_key = Some((self.content.to_string(), self.decimal_mark));
        self.cached_2d_box.clone_from(&mbox);
        self.cached_visual_slots = visual_slots;
        mbox
    }

    /// Returns the visual `SlotBox` index (`0..`) currently selected in `self.selected_range`
    /// (matching either a selected real `□` slot or an empty caret sitting on a ghost `□` slot).
    fn active_visual_slot(&self) -> Option<usize> {
        if !self.selected_range.is_empty()
            && let Some(idx) = self
                .cached_visual_slots
                .iter()
                .position(|slot| !slot.is_ghost && slot.orig_range == self.selected_range)
        {
            return Some(idx);
        }
        if self.selected_range.is_empty() {
            let caret = self.cursor_offset();
            return self
                .cached_visual_slots
                .iter()
                .position(|slot| slot.is_ghost && slot.orig_range.start == caret);
        }
        None
    }

    /// Updates theme colors and placeholder text without disturbing user input or cursor state.
    pub(crate) fn set_appearance(
        &mut self,
        palette: InputPalette,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        self.palette = palette;
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Updates only the placeholder text (e.g., when switching Graphing Studio modes).
    pub(crate) fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Updates only the color palette (used when syncing themes across solver/proof form inputs).
    pub(crate) fn set_palette_only(&mut self, palette: InputPalette, cx: &mut Context<'_, Self>) {
        self.palette = palette;
        cx.notify();
    }

    /// Returns the current text content.
    pub(crate) fn text(&self) -> &str {
        self.content.as_ref()
    }

    /// Replaces the entire input content and places the caret at the end.
    pub(crate) fn set_text(
        &mut self,
        text: impl Into<String>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let s = text.into();
        let len = s.len();
        self.content = s.into();
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed(self.content.to_string()));
        cx.notify();
    }

    /// Clears the input field.
    pub(crate) fn clear(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.set_text(String::new(), window, cx);
    }

    /// Inserts `template` (which may contain one or more `□` placeholder slots) at the current
    /// caret/selection. If non-placeholder text is selected and `template` contains `□`, the
    /// selected text fills the first slot and the next `□` (if any) is selected; otherwise the
    /// first `□` inside the inserted template is selected so typing replaces it immediately.
    pub(crate) fn insert_template(
        &mut self,
        template: &str,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let start = clamp_char_boundary(&self.content, self.selected_range.start);
        let end = clamp_char_boundary(&self.content, self.selected_range.end).max(start);
        let selected = &self.content[start..end];

        let (inserted, first_slot_rel) = if !selected.is_empty()
            && selected != SLOT_PLACEHOLDER
            && template.contains(SLOT_PLACEHOLDER)
        {
            let filled = template.replacen(SLOT_PLACEHOLDER, selected, 1);
            let next_rel = filled
                .find(SLOT_PLACEHOLDER)
                .map(|idx| idx..idx + SLOT_PLACEHOLDER.len());
            (filled, next_rel)
        } else {
            let rel = template
                .find(SLOT_PLACEHOLDER)
                .map(|idx| idx..idx + SLOT_PLACEHOLDER.len());
            (template.to_owned(), rel)
        };

        let mut next = String::with_capacity(self.content.len() + inserted.len());
        next.push_str(&self.content[0..start]);
        next.push_str(&inserted);
        next.push_str(&self.content[end..]);

        let next_sel = first_slot_rel.map_or_else(
            || {
                let caret = start + inserted.len();
                caret..caret
            },
            |rel| (start + rel.start)..(start + rel.end),
        );
        self.content = next.into();
        self.selected_range = next_sel;
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed(self.content.to_string()));
        cx.notify();
    }

    /// Replaces the entire input content with `template` and auto-selects its first `□` slot.
    pub(crate) fn set_template(
        &mut self,
        template: &str,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.content = template.to_owned().into();
        self.selected_range = find_next_slot(template, 0).unwrap_or(template.len()..template.len());
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed(self.content.to_string()));
        cx.notify();
    }

    /// Selects the first `□` placeholder slot in the input (returns `true` if one was found).
    pub(crate) fn select_first_slot(
        &mut self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if let Some(range) = find_next_slot(&self.content, 0) {
            self.selected_range = range;
            self.selection_reversed = false;
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
            true
        } else {
            false
        }
    }

    fn on_next_slot(&mut self, _: &InputNextSlot, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(range) = find_next_slot(&self.content, self.selected_range.end).or_else(|| {
            find_next_arg_span(
                &self.content,
                self.selected_range.end,
                self.decimal_mark,
                false,
            )
        }) {
            self.selected_range = range;
            self.selection_reversed = false;
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn on_prev_slot(&mut self, _: &InputPrevSlot, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(range) =
            find_prev_slot(&self.content, self.selected_range.start).or_else(|| {
                find_next_arg_span(
                    &self.content,
                    self.selected_range.start,
                    self.decimal_mark,
                    true,
                )
            })
        {
            self.selected_range = range;
            self.selection_reversed = false;
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    /// Inserts `snippet` at the current selection/caret, stepping the caret back by
    /// `caret_back_bytes` so cursor lands cleanly inside template parentheses (e.g. `sqrt(|)`).
    #[allow(dead_code)]
    pub(crate) fn insert_snippet(
        &mut self,
        snippet: &str,
        caret_back_bytes: usize,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let start = clamp_char_boundary(&self.content, self.selected_range.start);
        let end = clamp_char_boundary(&self.content, self.selected_range.end).max(start);
        let mut next = String::with_capacity(self.content.len() + snippet.len());
        next.push_str(&self.content[0..start]);
        next.push_str(snippet);
        next.push_str(&self.content[end..]);

        let raw_caret = (start + snippet.len()).saturating_sub(caret_back_bytes);
        let caret = clamp_char_boundary(&next, raw_caret);
        self.content = next.into();
        self.selected_range = caret..caret;
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed(self.content.to_string()));
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<'_, Self>) {
        let clamped = clamp_char_boundary(&self.content, offset);
        self.selected_range = clamped..clamped;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<'_, Self>) {
        let clamped = clamp_char_boundary(&self.content, offset);
        if self.selection_reversed {
            self.selected_range.start = clamped;
        } else {
            self.selected_range.end = clamped;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .char_indices()
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .char_indices()
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        clamp_char_boundary(
            &self.content,
            line.closest_index_for_x(position.x - bounds.left() + px(self.scroll_x)),
        )
    }

    fn on_backspace(
        &mut self,
        _: &InputBackspace,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some((next_content, next_sel)) = apply_smart_backspace(
            self.content.as_ref(),
            self.selected_range.clone(),
            self.math_2d_mode,
        ) {
            self.content = next_content.into();
            self.selected_range = next_sel;
            self.selection_reversed = false;
            self.marked_range = None;
            window.notify_text_input_changed(&self.focus_handle);
            cx.emit(InputEvent::Changed(self.content.to_string()));
            cx.notify();
        }
    }

    fn on_delete(&mut self, _: &InputDelete, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if next == self.cursor_offset() {
                return;
            }
            self.select_to(next, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn on_left(&mut self, _: &InputLeft, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx);
        }
    }

    fn on_right(&mut self, _: &InputRight, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx);
        }
    }

    fn on_select_left(
        &mut self,
        _: &InputSelectLeft,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn on_select_right(
        &mut self,
        _: &InputSelectRight,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn on_select_all(
        &mut self,
        _: &InputSelectAll,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    fn on_home(&mut self, _: &InputHome, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.move_to(0, window, cx);
    }

    fn on_end(&mut self, _: &InputEnd, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn on_paste(&mut self, _: &InputPaste, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let single_line = text.replace(['\r', '\n'], " ");
            let start = clamp_char_boundary(&self.content, self.selected_range.start);
            let end = clamp_char_boundary(&self.content, self.selected_range.end).max(start);
            let mut next = String::with_capacity(self.content.len() + single_line.len());
            next.push_str(&self.content[0..start]);
            next.push_str(&single_line);
            next.push_str(&self.content[end..]);
            self.content = next.into();
            let caret = start + single_line.len();
            self.selected_range = caret..caret;
            self.selection_reversed = false;
            self.marked_range = None;
            window.notify_text_input_changed(&self.focus_handle);
            cx.emit(InputEvent::Changed(self.content.to_string()));
            cx.notify();
        }
    }

    fn on_copy(&mut self, _: &InputCopy, _: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_owned(),
            ));
        }
    }

    fn on_cut(&mut self, _: &InputCut, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_owned(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_submit(&mut self, _: &InputSubmit, _: &mut Window, cx: &mut Context<'_, Self>) {
        let trimmed = self.content.trim().to_owned();
        if !trimmed.is_empty() {
            cx.emit(InputEvent::Submit(trimmed));
        }
    }

    #[allow(clippy::unused_self)]
    fn on_cancel(&mut self, _: &InputCancel, _: &mut Window, cx: &mut Context<'_, Self>) {
        cx.emit(InputEvent::Cancel);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if self.math_2d_mode
            && let (Some(mbox), Some(origin)) = (self.cached_2d_box.as_ref(), self.last_math_origin)
        {
            let lx = f32::from(event.position.x - origin.x);
            let ly = f32::from(event.position.y - origin.y);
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
                    let hit = lx >= *x - 5.0
                        && lx <= *x + *width + 5.0
                        && ly >= *y - 5.0
                        && ly <= *y + *height + 5.0;
                    if hit && let Some(slot) = self.cached_visual_slots.get(slot_idx) {
                        self.selected_range = slot.orig_range.clone();
                        self.selection_reversed = false;
                        self.is_selecting = false;
                        window.notify_text_selection_changed(&self.focus_handle);
                        cx.notify();
                        return;
                    }
                    slot_idx += 1;
                }
            }
            if lx < -4.0 {
                self.is_selecting = false;
                if event.modifiers.shift {
                    self.select_to(0, window, cx);
                } else {
                    self.move_to(0, window, cx);
                }
                return;
            }
            if lx > mbox.width + 8.0 {
                self.is_selecting = false;
                let end = self.content.len();
                if event.modifiers.shift {
                    self.select_to(end, window, cx);
                } else {
                    self.move_to(end, window, cx);
                }
                return;
            }
            // Map click onto the nearest spanned glyph inside the 2D formula so clicking any
            // character places the live 2D caret directly at that character.
            if let Some(offset) = hit_test_2d_char_offset(mbox, &self.content, lx, ly) {
                self.is_selecting = false;
                if event.modifiers.shift {
                    self.select_to(offset, window, cx);
                } else {
                    self.move_to(offset, window, cx);
                }
                return;
            }
            self.is_selecting = false;
            self.move_to(self.content.len(), window, cx);
            return;
        }
        self.is_selecting = true;
        let idx = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(idx, window, cx);
        } else {
            self.move_to(idx, window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<'_, Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }
}

impl EntityInputHandler for ExprInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        let start = clamp_char_boundary(&self.content, range.start);
        let end = clamp_char_boundary(&self.content, range.end).max(start);
        let safe_range = start..end;
        actual_range.replace(self.range_to_utf16(&safe_range));
        Some(self.content[safe_range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let interactive_typing = range_utf16.is_none() && self.marked_range.is_none();
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let (next, next_sel) = if interactive_typing {
            apply_typed_text(self.content.as_ref(), range, new_text, self.math_2d_mode)
        } else {
            let start = clamp_char_boundary(&self.content, range.start);
            let end = clamp_char_boundary(&self.content, range.end).max(start);
            let mut buf = String::with_capacity(self.content.len() + new_text.len());
            buf.push_str(&self.content[0..start]);
            buf.push_str(new_text);
            buf.push_str(&self.content[end..]);
            let caret = start + new_text.len();
            (buf, caret..caret)
        };

        self.content = next.into();
        self.selected_range = next_sel;
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed(self.content.to_string()));
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let start = clamp_char_boundary(&self.content, range.start);
        let end = clamp_char_boundary(&self.content, range.end).max(start);

        let mut next = String::with_capacity(self.content.len() + new_text.len());
        next.push_str(&self.content[0..start]);
        next.push_str(new_text);
        next.push_str(&self.content[end..]);
        self.content = next.into();

        if new_text.is_empty() {
            self.marked_range = None;
        } else {
            self.marked_range = Some(start..start + new_text.len());
        }

        let start_u16 = self.offset_to_utf16(start);
        let len_u16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16.map_or_else(
            || start + new_text.len()..start + new_text.len(),
            |sel| {
                let s = sel.start.min(len_u16);
                let e = sel.end.min(len_u16).max(s);
                let r = self.range_from_utf16(&(start_u16 + s..start_u16 + e));
                let rs = clamp_char_boundary(&self.content, r.start);
                let re = clamp_char_boundary(&self.content, r.end).max(rs);
                rs..re
            },
        );
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed(self.content.to_string()));
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + last_layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() + last_layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        pt: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&pt)?;
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.content {
            return None;
        }
        let utf8 = last_layout.closest_index_for_x(line_point.x);
        Some(self.offset_to_utf16(utf8))
    }
}

impl Focusable for ExprInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

struct InputTextElement {
    input: Entity<ExprInput>,
}

struct Math2dPrepaint {
    math_box: Arc<MathBox>,
    theme: Theme,
    active_slot: Option<usize>,
    cursor_offset: usize,
    selection_range: Option<(usize, usize)>,
}

struct InputPrepaint {
    math_2d: Option<Math2dPrepaint>,
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for InputTextElement {
    type RequestLayoutState = ();
    type PrepaintState = InputPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let active_2d = self.input.update(cx, |inp, _| inp.ensure_2d_cache());
        style.size.height = match active_2d {
            Some(mbox) => px((mbox.height() + 16.0).clamp(52.0, 148.0)).into(),
            None => window.line_height().into(),
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        if input.math_2d_mode
            && !input.content.trim().is_empty()
            && input.marked_range.is_none()
            && let Some(mbox) = input.cached_2d_box.clone()
        {
            let active_slot = input.active_visual_slot();
            let selection_range = (!input.selected_range.is_empty() && active_slot.is_none())
                .then_some((input.selected_range.start, input.selected_range.end));
            return InputPrepaint {
                math_2d: Some(Math2dPrepaint {
                    math_box: mbox,
                    theme: input.theme.clone(),
                    active_slot,
                    cursor_offset: input.cursor_offset(),
                    selection_range,
                }),
                line: None,
                cursor: None,
                selection: None,
            };
        }

        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor_idx = input.cursor_offset();
        let palette = input.palette;
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), palette.placeholder)
        } else {
            (content, palette.text)
        };

        let base_run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };

        let runs = if let Some(marked) = input.marked_range.as_ref() {
            vec![
                TextRun {
                    len: marked.start,
                    ..base_run.clone()
                },
                TextRun {
                    len: marked.end.saturating_sub(marked.start),
                    underline: Some(UnderlineStyle {
                        color: Some(base_run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..base_run.clone()
                },
                TextRun {
                    len: display_text.len().saturating_sub(marked.end),
                    ..base_run
                },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect()
        } else {
            vec![base_run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let caret_x = line.x_for_index(cursor_idx);
        let (selection, cursor) = if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + caret_x, bounds.top() + px(2.0)),
                        size(px(2.0), bounds.bottom() - bounds.top() - px(4.0)),
                    ),
                    palette.caret,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected_range.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected_range.end),
                            bounds.bottom(),
                        ),
                    ),
                    palette.selection,
                )),
                None,
            )
        };

        InputPrepaint {
            math_2d: None,
            line: Some(line),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(m2d) = prepaint.math_2d.take() {
            let mbox = m2d.math_box;
            let avail_w = f32::from(bounds.size.width).max(32.0);
            let caret_local_x = estimate_math_caret_x(&mbox, m2d.active_slot, m2d.cursor_offset);
            let prev_scroll = self.input.read(cx).scroll_x;
            let scroll_x =
                update_caret_scroll(prev_scroll, caret_local_x, mbox.width + 12.0, avail_w);
            let origin_y =
                bounds.origin.y + ((bounds.size.height - px(mbox.height())) * 0.5).max(px(0.0));
            let origin = point(bounds.origin.x + px(2.0 - scroll_x), origin_y);
            let show_caret = focus_handle.is_focused(window) && m2d.selection_range.is_none();
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint_math_box_interactive(
                    &mbox,
                    Bounds::new(origin, size(px(mbox.width), px(mbox.height()))),
                    &m2d.theme,
                    m2d.active_slot,
                    Some(m2d.cursor_offset),
                    m2d.selection_range,
                    show_caret,
                    window,
                    cx,
                );
            });
            self.input.update(cx, |input, _| {
                input.last_math_origin = Some(origin);
                input.last_bounds = Some(bounds);
                input.scroll_x = scroll_x;
            });
            return;
        }
        if let Some(line) = prepaint.line.take() {
            let avail_w = f32::from(bounds.size.width).max(32.0);
            let cursor_idx = self.input.read(cx).cursor_offset();
            let caret_local_x = f32::from(line.x_for_index(cursor_idx));
            let prev_scroll = self.input.read(cx).scroll_x;
            let total_w = f32::from(line.width) + 12.0;
            let scroll_x = update_caret_scroll(prev_scroll, caret_local_x, total_w, avail_w);
            let text_origin = point(bounds.origin.x - px(scroll_x), bounds.origin.y);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                if let Some(mut sel) = prepaint.selection.take() {
                    sel.bounds.origin.x -= px(scroll_x);
                    window.paint_quad(sel);
                }
                let _ = line.paint(
                    text_origin,
                    window.line_height(),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                if focus_handle.is_focused(window)
                    && let Some(mut cursor) = prepaint.cursor.take()
                {
                    cursor.bounds.origin.x -= px(scroll_x);
                    window.paint_quad(cursor);
                }
            });
            self.input.update(cx, |input, _| {
                input.last_layout = Some(line);
                input.last_bounds = Some(bounds);
                input.last_math_origin = None;
                input.scroll_x = scroll_x;
            });
        }
    }
}

impl Render for ExprInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let border = if focused {
            self.palette.border_focused
        } else {
            self.palette.border
        };

        let base = div()
            .flex()
            .items_center()
            .w_full()
            .key_context("MathrixInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_left))
            .on_action(cx.listener(Self::on_right))
            .on_action(cx.listener(Self::on_select_left))
            .on_action(cx.listener(Self::on_select_right))
            .on_action(cx.listener(Self::on_select_all))
            .on_action(cx.listener(Self::on_home))
            .on_action(cx.listener(Self::on_end))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_submit))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(Self::on_next_slot))
            .on_action(cx.listener(Self::on_prev_slot))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .overflow_hidden()
            .font_family(crate::theme_adapter::CODE_FONT_FAMILY)
            .text_size(px(self.text_size_px))
            .line_height(px((self.text_size_px * 1.45).round()))
            .text_color(self.palette.text)
            .child(InputTextElement { input: cx.entity() });

        if self.chrome == InputChrome::Borderless {
            if self.math_2d_mode {
                base.min_h(px(56.0)).px(px(6.0)).py(px(6.0))
            } else {
                base.px(px(10.0)).py(px(7.0))
            }
        } else {
            base.bg(self.palette.bg)
                .border_1()
                .border_color(border)
                .rounded(px(10.0))
                .px(px(if self.text_size_px <= 13.0 {
                    10.0
                } else {
                    14.0
                }))
                .py(px(if self.text_size_px <= 13.0 { 7.5 } else { 9.0 }))
        }
    }
}

fn update_caret_scroll(prev_scroll: f32, caret_x: f32, content_w: f32, avail_w: f32) -> f32 {
    let max_scroll = (content_w - avail_w).max(0.0);
    if max_scroll <= 0.5 {
        return 0.0;
    }
    let margin = 20.0_f32.min(avail_w * 0.25);
    let mut s = prev_scroll.clamp(0.0, max_scroll);
    if caret_x - s > avail_w - margin {
        s = caret_x - (avail_w - margin);
    } else if caret_x - s < margin {
        s = caret_x - margin;
    }
    s.clamp(0.0, max_scroll)
}

fn estimate_math_caret_x(math_box: &MathBox, active_slot: Option<usize>, cursor: usize) -> f32 {
    if let Some(target_slot) = active_slot {
        let mut slot_idx = 0usize;
        for item in &math_box.items {
            if let LayoutItem::SlotBox { x, width, .. } = item {
                if slot_idx == target_slot {
                    return *x + *width * 0.5;
                }
                slot_idx += 1;
            }
        }
    }
    let mut best_inside: Option<(usize, f32)> = None;
    let mut best_before: Option<(usize, f32)> = None;
    let mut max_end = 0usize;
    for item in &math_box.items {
        let (a, b, ix, iw) = match item {
            LayoutItem::GlyphRun {
                x,
                width,
                span: Some((a, b)),
                ..
            }
            | LayoutItem::SlotBox {
                x,
                width,
                span: Some((a, b)),
                ..
            } => (*a, *b, *x, *width),
            _ => continue,
        };
        max_end = max_end.max(b);
        if cursor >= a && cursor <= b {
            let span_len = b.saturating_sub(a);
            let frac = if span_len == 0 {
                0.0
            } else {
                (cursor - a) as f32 / (span_len as f32)
            };
            if best_inside.is_none_or(|(pl, _)| span_len < pl) {
                best_inside = Some((span_len, ix + iw * frac));
            }
        } else if b < cursor && best_before.is_none_or(|(pb, _)| b >= pb) {
            best_before = Some((b, ix + iw + 2.0));
        }
    }
    if let Some((_, x)) = best_inside {
        return x;
    }
    if cursor > max_end && max_end > 0 {
        return math_box.width + 2.0;
    }
    best_before.map_or(math_box.width + 2.0, |(_, x)| x)
}

fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Builds the live 2D `STIX Two Math` [`MathBox`] (`23 px`, auto-fitted down if taller than
/// `142 px`) and its visual `SlotBox` mapping for `content` under `decimal_mark`, using tolerant
/// mid-typing repair so incomplete integrals/matrices/parens never drop out of 2D rendering.
pub(crate) fn build_2d_math_box(
    content: &str,
    decimal_mark: DecimalMark,
) -> Option<(Arc<MathBox>, Vec<VisualSlot>)> {
    if content.trim().is_empty() || content.len() > 400 {
        return None;
    }
    let parsed = parse_tolerant_for_2d(content, decimal_mark)?;
    let dnode = surface_ast_to_dnode(&parsed.ast);
    let metrics = MathMetrics::stix_two_math();
    let mut raw_box = layout_dnode_with_role(&dnode, 23.0, &metrics, ColorRole::Ink);
    if raw_box.height() > 142.0 {
        let fitted_sz = (23.0 * 142.0 / raw_box.height()).clamp(15.5, 23.0);
        raw_box = layout_dnode_with_role(&dnode, fitted_sz, &metrics, ColorRole::Ink);
    }
    attach_source_spans(&parsed.ast, &mut raw_box);
    remap_math_box_spans(&mut raw_box, &parsed.repaired_to_orig);
    let visual_slots = map_visual_slots(&dnode, &parsed.slots);
    Some((Arc::new(raw_box), visual_slots))
}

/// Parses `raw` for live 2D rendering without mutating the user's text buffer.
///
/// 1. Normalizes locale decimals (`DecimalMark::Comma` -> `.`, `;` -> `,`, preserving exact 1-to-1
///    UTF-8 byte offsets) and tries a fast direct `parse`.
/// 2. If the expression is mid-typing (empty `()`, missing arg `(, x)` / `, )` / `, ,` / `[, ` /
///    `, ]`, dangling operator `x + ` / `x^` / `1/`, unclosed `(` / `[` / `"`, trailing decimal
///    mark), repairs a temporary scratch copy with ghost `□` slots and balanced closers while
///    recording exact byte offsets back into `raw`.
pub(crate) fn parse_tolerant_for_2d(
    raw: &str,
    decimal_mark: DecimalMark,
) -> Option<Tolerant2dParse> {
    if raw.trim().is_empty() {
        return None;
    }
    let normalized = crate::workspace::normalize_input_to_dot(raw, decimal_mark);
    let fast = parse(&normalized, &ParseConfig::default());
    // Note: empty `()` inside calls like `cos()` / `sqrt()` parses without error as a 0-arg call,
    // so run the tolerant pass when `()` appears (except `flint_status()`) to show an active ghost
    // `□` caret slot inside `cos(□)` / `√□`!
    let has_empty_call =
        normalized.contains("()") && !normalized.eq_ignore_ascii_case("flint_status()");
    if !fast.ast.has_errors() && !has_empty_call {
        let repaired_to_orig: Vec<usize> = (0..=normalized.len()).collect();
        let slots: Vec<VisualSlot> = raw
            .match_indices(SLOT_PLACEHOLDER)
            .map(|(idx, _)| VisualSlot {
                orig_range: idx..idx + SLOT_PLACEHOLDER.len(),
                is_ghost: false,
            })
            .collect();
        return Some(Tolerant2dParse {
            ast: fast.ast,
            repaired_to_orig,
            slots,
        });
    }

    let (repaired, repaired_to_orig, slots) = repair_incomplete_for_2d(&normalized, decimal_mark);
    let reparsed = parse(&repaired, &ParseConfig::default());
    if !reparsed.ast.has_errors() {
        return Some(Tolerant2dParse {
            ast: reparsed.ast,
            repaired_to_orig,
            slots,
        });
    }
    // If repair could not improve an already-valid `()` call, keep the valid fast AST.
    if !fast.ast.has_errors() {
        let id_map: Vec<usize> = (0..=normalized.len()).collect();
        let real_slots: Vec<VisualSlot> = raw
            .match_indices(SLOT_PLACEHOLDER)
            .map(|(idx, _)| VisualSlot {
                orig_range: idx..idx + SLOT_PLACEHOLDER.len(),
                is_ghost: false,
            })
            .collect();
        return Some(Tolerant2dParse {
            ast: fast.ast,
            repaired_to_orig: id_map,
            slots: real_slots,
        });
    }
    None
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum RepairSig {
    Start,
    OpenParen,
    OpenBracket,
    Comma,
    BinOp,
    Atom,
}

fn repair_incomplete_for_2d(
    normalized: &str,
    decimal_mark: DecimalMark,
) -> (String, Vec<usize>, Vec<VisualSlot>) {
    let mut out = String::with_capacity(normalized.len() + 24);
    let mut map = Vec::with_capacity(normalized.len() + 25);
    let mut slots = Vec::new();
    let mut open_stack: Vec<char> = Vec::new();
    let mut in_string = false;
    let mut last_sig = RepairSig::Start;

    let push_orig = |out: &mut String, map: &mut Vec<usize>, slice: &str, orig_pos: usize| {
        for (rel, ch) in slice.char_indices() {
            let pos = orig_pos + rel;
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            out.push_str(s);
            for _ in 0..s.len() {
                map.push(pos);
            }
        }
    };
    let push_ghost_slot =
        |out: &mut String, map: &mut Vec<usize>, slots: &mut Vec<VisualSlot>, orig_pos: usize| {
            out.push_str(SLOT_PLACEHOLDER);
            for _ in 0..SLOT_PLACEHOLDER.len() {
                map.push(orig_pos);
            }
            slots.push(VisualSlot {
                orig_range: orig_pos..orig_pos,
                is_ghost: true,
            });
        };
    let push_synth = |out: &mut String, map: &mut Vec<usize>, ch: char, orig_pos: usize| {
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        out.push_str(s);
        for _ in 0..s.len() {
            map.push(orig_pos);
        }
    };

    let mut iter = normalized.char_indices().peekable();
    while let Some((orig_i, ch)) = iter.next() {
        if in_string {
            push_orig(
                &mut out,
                &mut map,
                &normalized[orig_i..orig_i + ch.len_utf8()],
                orig_i,
            );
            if ch == '"' {
                in_string = false;
                last_sig = RepairSig::Atom;
            }
            continue;
        }
        if ch.is_whitespace() {
            push_orig(
                &mut out,
                &mut map,
                &normalized[orig_i..orig_i + ch.len_utf8()],
                orig_i,
            );
            continue;
        }
        if ch == '"' {
            push_orig(&mut out, &mut map, "\"", orig_i);
            in_string = true;
            continue;
        }
        if ch == '\u{25A1}' {
            push_orig(&mut out, &mut map, SLOT_PLACEHOLDER, orig_i);
            slots.push(VisualSlot {
                orig_range: orig_i..orig_i + SLOT_PLACEHOLDER.len(),
                is_ghost: false,
            });
            last_sig = RepairSig::Atom;
            continue;
        }
        if ch == '(' {
            push_orig(&mut out, &mut map, "(", orig_i);
            open_stack.push('(');
            last_sig = RepairSig::OpenParen;
            continue;
        }
        if ch == '[' {
            push_orig(&mut out, &mut map, "[", orig_i);
            open_stack.push('[');
            last_sig = RepairSig::OpenBracket;
            continue;
        }
        if ch == ',' {
            // Trailing Turkish decimal comma at top level (e.g. `3,` while typing `3,14`):
            // skip it visually so `3,` stays rendered as 2D `3` until the next digit arrives.
            if open_stack.is_empty()
                && decimal_mark == DecimalMark::Comma
                && orig_i > 0
                && normalized.as_bytes()[orig_i - 1].is_ascii_digit()
            {
                continue;
            }
            if matches!(
                last_sig,
                RepairSig::Start
                    | RepairSig::OpenParen
                    | RepairSig::OpenBracket
                    | RepairSig::Comma
                    | RepairSig::BinOp
            ) {
                push_ghost_slot(&mut out, &mut map, &mut slots, orig_i);
            }
            push_orig(&mut out, &mut map, ",", orig_i);
            last_sig = RepairSig::Comma;
            continue;
        }
        if ch == ')' || ch == ']' {
            let expected_open = if ch == ')' { '(' } else { '[' };
            if matches!(
                last_sig,
                RepairSig::OpenParen | RepairSig::OpenBracket | RepairSig::Comma | RepairSig::BinOp
            ) {
                push_ghost_slot(&mut out, &mut map, &mut slots, orig_i);
                last_sig = RepairSig::Atom;
            }
            if open_stack.contains(&expected_open) {
                while let Some(top) = open_stack.pop() {
                    if top == expected_open {
                        push_orig(
                            &mut out,
                            &mut map,
                            &normalized[orig_i..orig_i + ch.len_utf8()],
                            orig_i,
                        );
                        last_sig = RepairSig::Atom;
                        break;
                    }
                    let synth_close = if top == '(' { ')' } else { ']' };
                    push_synth(&mut out, &mut map, synth_close, orig_i);
                    last_sig = RepairSig::Atom;
                }
            }
            continue;
        }
        if ch == '.' {
            let next_is_digit = iter.peek().is_some_and(|&(_, nc)| nc.is_ascii_digit());
            if !next_is_digit {
                // Skip trailing `.` while typing `3.` -> `3.14` so 2D never flickers to text.
                continue;
            }
            push_orig(&mut out, &mut map, ".", orig_i);
            last_sig = RepairSig::Atom;
            continue;
        }
        if ch == '!' {
            if iter.peek().is_some_and(|&(_, nc)| nc == '=') {
                let (_, _) = iter.next().expect("peeked '='");
                if matches!(
                    last_sig,
                    RepairSig::Start
                        | RepairSig::OpenParen
                        | RepairSig::OpenBracket
                        | RepairSig::Comma
                        | RepairSig::BinOp
                ) {
                    push_ghost_slot(&mut out, &mut map, &mut slots, orig_i);
                }
                push_orig(&mut out, &mut map, "!=", orig_i);
                last_sig = RepairSig::BinOp;
            } else {
                push_orig(&mut out, &mut map, "!", orig_i);
                last_sig = RepairSig::Atom;
            }
            continue;
        }
        if matches!(ch, '+' | '-' | '\u{2212}') {
            // Unary prefix `+` / `-` is valid without a left-hand operand; still sets `BinOp` so
            // a trailing `+` / `-` before `,`/`)`/`]`/EOF receives a ghost `□` after it.
            push_orig(
                &mut out,
                &mut map,
                &normalized[orig_i..orig_i + ch.len_utf8()],
                orig_i,
            );
            last_sig = RepairSig::BinOp;
            continue;
        }
        if ch == '\u{221A}' {
            // Prefix radical `√` expects a radicand after it.
            push_orig(
                &mut out,
                &mut map,
                &normalized[orig_i..orig_i + ch.len_utf8()],
                orig_i,
            );
            last_sig = RepairSig::BinOp;
            continue;
        }
        if matches!(
            ch,
            '*' | '\u{00B7}'
                | '\u{00D7}'
                | '/'
                | '\u{00F7}'
                | '^'
                | '='
                | '<'
                | '>'
                | '\u{2264}'
                | '\u{2265}'
                | '\u{2260}'
        ) {
            if matches!(
                last_sig,
                RepairSig::Start
                    | RepairSig::OpenParen
                    | RepairSig::OpenBracket
                    | RepairSig::Comma
                    | RepairSig::BinOp
            ) {
                push_ghost_slot(&mut out, &mut map, &mut slots, orig_i);
            }
            let two_char =
                matches!(ch, '=' | '<' | '>') && iter.peek().is_some_and(|&(_, nc)| nc == '=');
            if two_char {
                let (next_i, next_ch) = iter.next().expect("peeked '='");
                push_orig(
                    &mut out,
                    &mut map,
                    &normalized[orig_i..next_i + next_ch.len_utf8()],
                    orig_i,
                );
            } else {
                push_orig(
                    &mut out,
                    &mut map,
                    &normalized[orig_i..orig_i + ch.len_utf8()],
                    orig_i,
                );
            }
            last_sig = RepairSig::BinOp;
            continue;
        }

        push_orig(
            &mut out,
            &mut map,
            &normalized[orig_i..orig_i + ch.len_utf8()],
            orig_i,
        );
        last_sig = RepairSig::Atom;
    }

    let eof = normalized.len();
    if in_string {
        push_synth(&mut out, &mut map, '"', eof);
        last_sig = RepairSig::Atom;
    }
    if matches!(
        last_sig,
        RepairSig::OpenParen | RepairSig::OpenBracket | RepairSig::Comma | RepairSig::BinOp
    ) {
        push_ghost_slot(&mut out, &mut map, &mut slots, eof);
    }
    while let Some(top) = open_stack.pop() {
        let synth_close = if top == '(' { ')' } else { ']' };
        push_synth(&mut out, &mut map, synth_close, eof);
    }
    map.push(eof);
    (out, map, slots)
}

fn remap_math_box_spans(mbox: &mut MathBox, map: &[usize]) {
    let max_idx = map.len().saturating_sub(1);
    for item in &mut mbox.items {
        match item {
            LayoutItem::GlyphRun {
                span: Some((a, b)), ..
            }
            | LayoutItem::SlotBox {
                span: Some((a, b)), ..
            } => {
                let na = map[(*a).min(max_idx)];
                let nb = map[(*b).min(max_idx)].max(na);
                *a = na;
                *b = nb;
            }
            _ => {}
        }
    }
}

/// Applies interactive text insertion with smart auto-closing `(` -> `(|)` and skip-over `)`.
pub(crate) fn apply_typed_text(
    content: &str,
    selected_range: Range<usize>,
    new_text: &str,
    math_2d_mode: bool,
) -> (String, Range<usize>) {
    let start = clamp_char_boundary(content, selected_range.start);
    let end = clamp_char_boundary(content, selected_range.end).max(start);
    let selected = &content[start..end];

    if math_2d_mode && new_text == "(" && (selected.is_empty() || selected == SLOT_PLACEHOLDER) {
        let mut next = String::with_capacity(content.len() + 2);
        next.push_str(&content[..start]);
        next.push_str("()");
        next.push_str(&content[end..]);
        let caret = start + 1;
        return (next, caret..caret);
    }
    if math_2d_mode && new_text == ")" && selected.is_empty() && content[end..].starts_with(')') {
        let caret = end + 1;
        return (content.to_owned(), caret..caret);
    }

    let mut next = String::with_capacity(content.len() + new_text.len());
    next.push_str(&content[..start]);
    next.push_str(new_text);
    next.push_str(&content[end..]);
    let caret = start + new_text.len();
    (next, caret..caret)
}

/// Applies one `Backspace` action with:
/// 1. Auto-pair deletion: pressing `Backspace` inside empty `(|)` deletes both `(` and `)`.
/// 2. Empty-slot protection: deleting the final character of a structured math argument or matrix
///    cell (`integrate(x|, x)`, `[[4|, 1], [2, 3]]`, `(x|)/(2)`) replaces the vacated slot with a
///    selected `□` placeholder so the 2D integral/fraction/matrix never collapses. Pressing
///    `Backspace` on an already-selected `□` or selecting the entire buffer deletes normally.
pub(crate) fn apply_smart_backspace(
    content: &str,
    selected_range: Range<usize>,
    math_2d_mode: bool,
) -> Option<(String, Range<usize>)> {
    let (del_start, del_end) = if selected_range.is_empty() {
        let cursor = clamp_char_boundary(content, selected_range.start);
        if cursor == 0 {
            return None;
        }
        if math_2d_mode && content[..cursor].ends_with('(') && content[cursor..].starts_with(')') {
            (cursor - 1, cursor + 1)
        } else {
            let prev = content
                .char_indices()
                .rev()
                .find_map(|(idx, _)| (idx < cursor).then_some(idx))
                .unwrap_or(0);
            (prev, cursor)
        }
    } else {
        let s = clamp_char_boundary(content, selected_range.start);
        let e = clamp_char_boundary(content, selected_range.end).max(s);
        if s == e {
            return None;
        }
        (s, e)
    };

    let deleted = &content[del_start..del_end];
    let deleting_all = del_start == 0 && del_end == content.len();
    let deleting_slot = deleted == SLOT_PLACEHOLDER;

    let left = &content[..del_start];
    let right = &content[del_end..];
    let preserve_slot =
        math_2d_mode && !deleting_all && !deleting_slot && vacates_structured_slot(left, right);

    if preserve_slot {
        let mut next = String::with_capacity(content.len() + SLOT_PLACEHOLDER.len());
        next.push_str(left);
        next.push_str(SLOT_PLACEHOLDER);
        next.push_str(right);
        let slot_end = del_start + SLOT_PLACEHOLDER.len();
        Some((next, del_start..slot_end))
    } else {
        let mut next = String::with_capacity(content.len());
        next.push_str(left);
        next.push_str(right);
        Some((next, del_start..del_start))
    }
}

fn vacates_structured_slot(left: &str, right: &str) -> bool {
    let lc = left.trim_end().chars().last();
    let rc = right.trim_start().chars().next();
    matches!(
        (lc, rc),
        (Some('(' | ',' | ';'), Some(',' | ';' | ')'))
            | (Some('[' | ',' | ';'), Some(',' | ';' | ']'))
    )
}

/// Maps each visual [`LayoutItem::SlotBox`] index (`0..`) emitted by `mathrix-mathlayout` to
/// its corresponding [`VisualSlot`] in the source text (accounting for visual argument
/// reordering in definite integrals `∫_a^b f dx` and limits `lim_{x→a} f`).
pub(crate) fn map_visual_slots(dnode: &DNode, text_slots: &[VisualSlot]) -> Vec<VisualSlot> {
    if text_slots.is_empty() {
        return Vec::new();
    }
    let mut order = Vec::with_capacity(text_slots.len());
    collect_visual_slot_indices(dnode, 0, &mut order);
    order
        .into_iter()
        .filter_map(|src_idx| text_slots.get(src_idx).cloned())
        .collect()
}

fn count_dnode_slots(node: &DNode) -> usize {
    match node {
        DNode::Sym(s) => usize::from(s == SLOT_PLACEHOLDER),
        DNode::Paren(inner) | DNode::Neg(inner) | DNode::Factorial(inner) => {
            count_dnode_slots(inner)
        }
        DNode::Sum(terms) => terms.iter().map(|(_, n)| count_dnode_slots(n)).sum(),
        DNode::Product(factors) => factors.iter().map(count_dnode_slots).sum(),
        DNode::Frac(a, b) | DNode::Pow(a, b) | DNode::Rel { lhs: a, rhs: b, .. } => {
            count_dnode_slots(a) + count_dnode_slots(b)
        }
        DNode::Root { index, radicand } => {
            index.as_deref().map_or(0, count_dnode_slots) + count_dnode_slots(radicand)
        }
        DNode::Apply { args, .. } => args.iter().map(count_dnode_slots).sum(),
        DNode::Matrix { entries, .. } => entries.iter().map(count_dnode_slots).sum(),
        _ => 0,
    }
}

fn collect_visual_slot_indices(node: &DNode, base: usize, out: &mut Vec<usize>) {
    match node {
        DNode::Sym(s) if s == SLOT_PLACEHOLDER => out.push(base),
        DNode::Paren(inner) | DNode::Neg(inner) | DNode::Factorial(inner) => {
            collect_visual_slot_indices(inner, base, out);
        }
        DNode::Sum(terms) => {
            let mut cur = base;
            for (_, n) in terms {
                collect_visual_slot_indices(n, cur, out);
                cur += count_dnode_slots(n);
            }
        }
        DNode::Product(factors) => {
            let mut cur = base;
            for f in factors {
                collect_visual_slot_indices(f, cur, out);
                cur += count_dnode_slots(f);
            }
        }
        DNode::Frac(a, b) | DNode::Pow(a, b) | DNode::Rel { lhs: a, rhs: b, .. } => {
            collect_visual_slot_indices(a, base, out);
            collect_visual_slot_indices(b, base + count_dnode_slots(a), out);
        }
        DNode::Root { index, radicand } => {
            let idx_cnt = index.as_deref().map_or(0, count_dnode_slots);
            if let Some(i) = index {
                collect_visual_slot_indices(i, base, out);
            }
            collect_visual_slot_indices(radicand, base + idx_cnt, out);
        }
        DNode::Matrix { entries, .. } => {
            let mut cur = base;
            for e in entries {
                collect_visual_slot_indices(e, cur, out);
                cur += count_dnode_slots(e);
            }
        }
        DNode::Apply { name, args } => {
            let mut offs = Vec::with_capacity(args.len());
            let mut cur = base;
            for a in args {
                offs.push(cur);
                cur += count_dnode_slots(a);
            }
            if (name.eq_ignore_ascii_case("integrate") || name.eq_ignore_ascii_case("int"))
                && args.len() == 4
            {
                // Matches `mathrix-mathlayout::layout_integral`: upper, lower, integrand, var.
                for idx in [3, 2, 0, 1] {
                    collect_visual_slot_indices(&args[idx], offs[idx], out);
                }
            } else if (name.eq_ignore_ascii_case("limit") || name.eq_ignore_ascii_case("lim"))
                && (args.len() == 3 || args.len() == 4)
            {
                // Matches `mathrix-mathlayout::layout_apply` limit: var, point, body.
                for idx in [1, 2, 0] {
                    collect_visual_slot_indices(&args[idx], offs[idx], out);
                }
            } else {
                for (a, off) in args.iter().zip(offs) {
                    collect_visual_slot_indices(a, off, out);
                }
            }
        }
        _ => {}
    }
}

/// Maps a 2D box-local mouse click `(lx, ly)` to the closest UTF-8 character offset in `content`.
fn hit_test_2d_char_offset(mbox: &MathBox, content: &str, lx: f32, ly: f32) -> Option<usize> {
    let mut best: Option<(f32, usize)> = None;
    for item in &mbox.items {
        let (a, b, ix, iy_top, iw, ih) = match item {
            LayoutItem::GlyphRun {
                x,
                y,
                width,
                font_size,
                span: Some((a, b)),
                ..
            } => (
                *a,
                *b,
                *x,
                *y - *font_size * 0.85,
                *width,
                *font_size * 1.15,
            ),
            LayoutItem::SlotBox {
                x,
                y,
                width,
                height,
                span: Some((a, b)),
                ..
            } => (*a, *b, *x, *y, *width, *height),
            _ => continue,
        };
        let dx = if lx < ix {
            ix - lx
        } else if lx > ix + iw {
            lx - (ix + iw)
        } else {
            0.0
        };
        let dy = if ly < iy_top {
            iy_top - ly
        } else if ly > iy_top + ih {
            ly - (iy_top + ih)
        } else {
            0.0
        };
        let dist2 = dx * dx + dy * dy;
        let frac = if iw <= 0.5 {
            0.0
        } else {
            ((lx - ix) / iw).clamp(0.0, 1.0)
        };
        let raw_off = a + (((b.saturating_sub(a)) as f32) * frac).round() as usize;
        let off = clamp_char_boundary(content, raw_off);
        if best.is_none_or(|(prev_d2, _)| dist2 < prev_d2) {
            best = Some((dist2, off));
        }
    }
    best.map(|(_, off)| off)
}

/// Cycles through top-level structured arguments (function args, fraction num/den, power base/exp,
/// matrix cells — including matrices wrapped in `det`/`inv`/`rref`/`eig`) via `Tab` / `Shift+Tab`
/// even after all `□` placeholders have been filled or while an argument is mid-typing.
pub(crate) fn find_next_arg_span(
    text: &str,
    cursor_byte: usize,
    decimal_mark: DecimalMark,
    reverse: bool,
) -> Option<Range<usize>> {
    let parsed = parse_tolerant_for_2d(text, decimal_mark)?;
    let spans = collect_top_level_arg_spans(&parsed.ast, &parsed.repaired_to_orig, text.len());
    if spans.is_empty() {
        return None;
    }
    if reverse {
        spans
            .iter()
            .rev()
            .find(|r| r.end <= cursor_byte)
            .or_else(|| spans.last())
            .cloned()
    } else {
        spans
            .iter()
            .find(|r| r.start >= cursor_byte)
            .or_else(|| spans.first())
            .cloned()
    }
}

fn collect_top_level_arg_spans(
    ast: &SurfaceAst,
    repaired_to_orig: &[usize],
    max_len: usize,
) -> Vec<Range<usize>> {
    let mut root = ast.root;
    while let SNodeKind::Paren(inner) = ast.get(root).kind {
        root = inner;
    }
    let map_idx = |b: u32| -> usize {
        let clamped = (b as usize).min(repaired_to_orig.len().saturating_sub(1));
        repaired_to_orig[clamped].min(max_len)
    };
    let push_id = |out: &mut Vec<Range<usize>>, id| {
        let sp = ast.get(id).span;
        let s = map_idx(sp.start);
        let e = map_idx(sp.end);
        if s < e {
            out.push(s..e);
        }
    };
    let mut out = Vec::new();
    match &ast.get(root).kind {
        SNodeKind::Call { args, .. } => {
            if args.len() == 1
                && let SNodeKind::Matrix { rows } = &ast.get(args[0]).kind
            {
                for row in rows {
                    for &cell in row {
                        push_id(&mut out, cell);
                    }
                }
            } else {
                for &a in args {
                    push_id(&mut out, a);
                }
            }
        }
        SNodeKind::Div(a, b) | SNodeKind::Pow(a, b) | SNodeKind::Rel { lhs: a, rhs: b, .. } => {
            push_id(&mut out, *a);
            push_id(&mut out, *b);
        }
        SNodeKind::Sqrt { index, radicand } => {
            if let Some(i) = index {
                push_id(&mut out, *i);
            }
            push_id(&mut out, *radicand);
        }
        SNodeKind::Matrix { rows } => {
            for row in rows {
                for &cell in row {
                    push_id(&mut out, cell);
                }
            }
        }
        _ => {}
    }
    out.sort_by_key(|r| r.start);
    out
}

/// Finds the next `□` placeholder slot at or after `from_byte`, wrapping around to the start.
pub(crate) fn find_next_slot(text: &str, from_byte: usize) -> Option<Range<usize>> {
    let start = clamp_char_boundary(text, from_byte);
    if let Some(rel) = text[start..].find(SLOT_PLACEHOLDER) {
        let abs = start + rel;
        return Some(abs..abs + SLOT_PLACEHOLDER.len());
    }
    text.find(SLOT_PLACEHOLDER)
        .map(|abs| abs..abs + SLOT_PLACEHOLDER.len())
}

/// Finds the previous `□` placeholder slot strictly before `before_byte`, wrapping around to the end.
pub(crate) fn find_prev_slot(text: &str, before_byte: usize) -> Option<Range<usize>> {
    let end = clamp_char_boundary(text, before_byte);
    if let Some(abs) = text[..end].rfind(SLOT_PLACEHOLDER) {
        return Some(abs..abs + SLOT_PLACEHOLDER.len());
    }
    text.rfind(SLOT_PLACEHOLDER)
        .map(|abs| abs..abs + SLOT_PLACEHOLDER.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_navigation_cycles_forward_and_backward_cleanly() {
        let s = "(□)/(□) + comb(□, □)";
        let s1 = find_next_slot(s, 0).expect("slot 1");
        assert_eq!(&s[s1.clone()], SLOT_PLACEHOLDER);
        let s2 = find_next_slot(s, s1.end).expect("slot 2");
        assert!(s2.start > s1.end);
        let s3 = find_next_slot(s, s2.end).expect("slot 3");
        let s4 = find_next_slot(s, s3.end).expect("slot 4");
        // Wrap forward to slot 1
        assert_eq!(find_next_slot(s, s4.end), Some(s1.clone()));
        // Shift+Tab backward from slot 1 wraps to slot 4
        assert_eq!(find_prev_slot(s, s1.start), Some(s4.clone()));
        assert_eq!(find_prev_slot(s, s4.start), Some(s3));
        // No slots returns None
        assert_eq!(find_next_slot("x^2 + 1", 0), None);
        assert_eq!(find_prev_slot("x^2 + 1", 3), None);
    }

    #[test]
    fn sprint10_2d_arrow_key_editing_and_tab_argument_cycling_work_cleanly() {
        // Simulate: insert `integrate(□, x)` -> type `cosx` -> Left, Left, Backspace, `2`, Right
        let mut text = "integrate(\u{25A1}, x)".to_owned();
        let slot = find_next_slot(&text, 0).expect("first slot");
        text.replace_range(slot.clone(), "cosx");
        assert_eq!(text, "integrate(cosx, x)");
        let mut cursor = slot.start + "cosx".len(); // right after `cosx` (byte 14)

        // Left, Left -> between `co` and `sx`
        cursor -= 1; // `cos|x`
        cursor -= 1; // `co|sx`
        // Backspace -> delete `o` -> `c|sx`
        let prev = text[..cursor].char_indices().next_back().unwrap().0;
        text.replace_range(prev..cursor, "");
        cursor = prev;
        // Type `2` -> `c2|sx`
        text.insert(cursor, '2');
        cursor += 1;
        // Right -> `c2s|x`
        cursor += 1;
        assert_eq!(text, "integrate(c2sx, x)");
        assert_eq!(&text[cursor..=cursor], "x");

        // Verify source spans attach onto the laid-out 2D MathBox for live caret rendering
        let parsed = parse(&text, &ParseConfig::default());
        assert!(!parsed.ast.has_errors());
        let dnode = surface_ast_to_dnode(&parsed.ast);
        let mut mbox =
            layout_dnode_with_role(&dnode, 20.5, &MathMetrics::default_tex(), ColorRole::Ink);
        attach_source_spans(&parsed.ast, &mut mbox);
        assert!(
            mbox.items.iter().any(|it| matches!(
                it,
                LayoutItem::GlyphRun {
                    span: Some((a, b)),
                    ..
                } if *a <= cursor && cursor <= *b
            )),
            "expected a spanned GlyphRun covering cursor offset {cursor}"
        );

        // Verify Tab / Shift+Tab cycles cleanly across filled arguments (`c2sx` <-> `x`)
        let arg1 = find_next_arg_span(&text, 0, DecimalMark::Dot, false).expect("arg1");
        assert_eq!(&text[arg1.clone()], "c2sx");
        let arg2 = find_next_arg_span(&text, arg1.end, DecimalMark::Dot, false).expect("arg2");
        assert_eq!(&text[arg2.clone()], "x");
        let wrap = find_next_arg_span(&text, arg2.end, DecimalMark::Dot, false).expect("wrap");
        assert_eq!(wrap, arg1);
        let back = find_next_arg_span(&text, arg2.start, DecimalMark::Dot, true).expect("back");
        assert_eq!(back, arg1);
    }

    #[test]
    fn sprint15_turkish_comma_mode_templates_render_2d_math_boxes() {
        for tpl in [
            "integrate(□, x)",
            "integrate(□, x, □, □)",
            "limit(□, x, □, \"+\")",
            "[[□, □], [□, □]]",
            "[[□, □, □], [□, □, □], [□, □, □]]",
        ] {
            let (mbox, visual_slots) = build_2d_math_box(tpl, DecimalMark::Comma)
                .unwrap_or_else(|| panic!("expected 2D MathBox in Comma mode for `{tpl}`"));
            assert!(
                mbox.width > 0.0 && mbox.height() > 0.0,
                "non-empty 2D box expected for `{tpl}`"
            );
            let real_slot_count = tpl.matches(SLOT_PLACEHOLDER).count();
            assert_eq!(
                visual_slots.len(),
                real_slot_count,
                "visual slot count mismatch for `{tpl}`"
            );
            assert!(
                visual_slots.iter().all(|s| !s.is_ghost),
                "complete template `{tpl}` should only contain real slots"
            );
        }
    }

    #[test]
    fn sprint15_tolerant_2d_parser_keeps_incomplete_expressions_in_2d() {
        for (incomplete, expect_ghost) in [
            ("integrate(x + , x)", true),
            ("integrate(cos(), x)", true),
            ("sin(x + 1", false),
            ("[[1, ], [3, 4]]", true),
            ("1 + ", true),
            ("sqrt()", true),
            ("integrate(x, , 0, 1)", true),
            ("3,", false),
        ] {
            let (mbox, slots) = build_2d_math_box(incomplete, DecimalMark::Comma)
                .unwrap_or_else(|| panic!("tolerant 2D failed for `{incomplete}`"));
            assert!(
                mbox.width > 0.0 && mbox.height() > 0.0,
                "empty tolerant 2D box for `{incomplete}`"
            );
            if expect_ghost {
                assert!(
                    slots.iter().any(|s| s.is_ghost),
                    "expected a synthetic ghost □ slot for `{incomplete}`"
                );
            }
        }

        // Verify byte-offset remapping on `integrate(x + , x)` places ghost slot at byte 14.
        let src = "integrate(x + , x)";
        let (_, slots) = build_2d_math_box(src, DecimalMark::Dot).expect("2D box");
        assert_eq!(slots.len(), 1);
        assert!(slots[0].is_ghost);
        assert_eq!(slots[0].orig_range, 14..14);
    }

    #[test]
    fn sprint15_smart_backspace_protects_empty_slots_and_auto_pairs_parens() {
        // 1. Auto-close `(` -> `(|)` and skip-over `)`
        let (s1, sel1) = apply_typed_text("cos", 3..3, "(", true);
        assert_eq!(s1, "cos()");
        assert_eq!(sel1, 4..4);
        let (s2, sel2) = apply_typed_text(&s1, sel1.clone(), ")", true);
        assert_eq!(s2, "cos()");
        assert_eq!(sel2, 5..5);

        // 2. Backspace inside empty `(|)` deletes both `(` and `)`
        let (s3, sel3) = apply_smart_backspace("cos()", 4..4, true).expect("delete pair");
        assert_eq!(s3, "cos");
        assert_eq!(sel3, 3..3);

        // 3. Backspace on final char in `integrate(x|, x)` protects slot with selected `□`
        let (s4, sel4) =
            apply_smart_backspace("integrate(x, x)", 11..11, true).expect("protect integral slot");
        assert_eq!(s4, "integrate(□, x)");
        assert_eq!(&s4[sel4.clone()], SLOT_PLACEHOLDER);

        // Second Backspace on already-selected `□` deletes normally (no trap)
        let (s5, sel5) = apply_smart_backspace(&s4, sel4, true).expect("delete selected slot");
        assert_eq!(s5, "integrate(, x)");
        assert_eq!(sel5, 10..10);

        // 4. Backspace on final char in matrix cell `[[4|, 1], [2, 3]]` preserves `□`
        let (m1, msel1) =
            apply_smart_backspace("[[4, 1], [2, 3]]", 3..3, true).expect("protect matrix slot");
        assert_eq!(m1, "[[□, 1], [2, 3]]");
        assert_eq!(&m1[msel1.clone()], SLOT_PLACEHOLDER);

        // 5. Select-all + Backspace clears cleanly without inserting `□`
        let (cleared, csel) =
            apply_smart_backspace("integrate(x, x)", 0..15, true).expect("clear all");
        assert_eq!(cleared, "");
        assert_eq!(csel, 0..0);
    }

    #[test]
    fn sprint15_tab_navigation_traverses_3x3_matrix_and_definite_integral() {
        // 3x3 matrix: Tab visits all 9 cells in row-major order and wraps cleanly
        let mat = "[[1, 2, 3], [4, 5, 6], [7, 8, 9]]";
        let mut cursor = 0usize;
        let mut visited = Vec::new();
        for _ in 0..9 {
            let span =
                find_next_arg_span(mat, cursor, DecimalMark::Comma, false).expect("matrix cell");
            visited.push(mat[span.clone()].to_owned());
            cursor = span.end;
        }
        assert_eq!(visited, ["1", "2", "3", "4", "5", "6", "7", "8", "9"]);
        let wrap = find_next_arg_span(mat, cursor, DecimalMark::Comma, false).expect("wrap");
        assert_eq!(&mat[wrap.clone()], "1");
        let prev = find_next_arg_span(mat, wrap.start, DecimalMark::Comma, true).expect("prev");
        assert_eq!(&mat[prev], "9");

        // Definite integral: Tab visits all 4 fields (`cos(x)`, `x`, `0`, `pi/2`)
        let def_int = "integrate(cos(x), x, 0, pi/2)";
        let mut icur = 0usize;
        let mut fields = Vec::new();
        for _ in 0..4 {
            let span =
                find_next_arg_span(def_int, icur, DecimalMark::Comma, false).expect("int arg");
            fields.push(def_int[span.clone()].to_owned());
            icur = span.end;
        }
        assert_eq!(fields, ["cos(x)", "x", "0", "pi/2"]);
    }
}
