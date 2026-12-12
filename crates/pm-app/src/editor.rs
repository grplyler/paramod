//! Text editing widget used for the code editor (multi-line, line numbers, highlighting,
//! diagnostics), the chat prompt and single-line inputs. Each visible line is shaped on its own.
use crate::theme::Theme;
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window,
    actions, fill, point, prelude::*, px, relative, size,
};
use pm_core::Severity;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(
    text_editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        SelectAll,
        Paste,
        Copy,
        Cut,
        Newline,
        ShiftNewline,
        Tab,
        Undo,
        Redo,
        Escape,
    ]
);

pub const KEY_CONTEXT: &str = "TextEditor";

pub fn bind_keys(cx: &mut App) {
    let c = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("cmd-shift-left", SelectHome, c),
        KeyBinding::new("cmd-shift-right", SelectEnd, c),
        KeyBinding::new("cmd-up", DocStart, c),
        KeyBinding::new("cmd-down", DocEnd, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("ctrl-a", SelectAll, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("ctrl-v", Paste, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("ctrl-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("ctrl-x", Cut, c),
        KeyBinding::new("enter", Newline, c),
        KeyBinding::new("shift-enter", ShiftNewline, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("ctrl-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
        KeyBinding::new("ctrl-y", Redo, c),
        KeyBinding::new("escape", Escape, c),
    ]);
}

#[derive(Clone, Copy, Debug)]
pub struct EditorOpts {
    pub multiline: bool,
    pub line_numbers: bool,
    pub highlight: bool,
    /// Enter emits `Submit` (shift-enter inserts a newline when multiline).
    pub submit_on_enter: bool,
    /// Grow with content up to this many rows; `None` fills the parent.
    pub max_rows: Option<usize>,
    pub font_size: f32,
    pub line_height: f32,
}

impl EditorOpts {
    pub fn code() -> Self {
        Self {
            multiline: true,
            line_numbers: true,
            highlight: true,
            submit_on_enter: false,
            max_rows: None,
            font_size: 12.5,
            line_height: 19.,
        }
    }
    pub fn single_line() -> Self {
        Self {
            multiline: false,
            line_numbers: false,
            highlight: false,
            submit_on_enter: true,
            max_rows: Some(1),
            font_size: 12.,
            line_height: 18.,
        }
    }
    pub fn prompt() -> Self {
        Self {
            multiline: true,
            line_numbers: false,
            highlight: false,
            submit_on_enter: true,
            max_rows: Some(6),
            font_size: 12.5,
            line_height: 18.,
        }
    }
}

pub enum EditorEvent {
    /// Text changed by the user.
    Changed,
    /// Enter pressed with `submit_on_enter`.
    Submit,
    /// Escape pressed / focus should go elsewhere.
    Cancel,
}

pub struct TextEditor {
    focus: FocusHandle,
    text: String,
    line_starts: Vec<usize>,
    sel: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    pub opts: EditorOpts,
    placeholder: SharedString,
    scroll_y: Pixels,
    autoscroll: bool,
    goal_x: Option<Pixels>,
    selecting: bool,
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    /// Byte ranges to underline.
    diagnostics: Vec<(Range<usize>, Severity)>,
    /// Line to flash (1-based) after a jump.
    highlight_line: Option<usize>,
    // Layout cache from the last paint.
    text_bounds: Option<Bounds<Pixels>>,
    visible: Vec<(usize, ShapedLine)>,
}

impl EventEmitter<EditorEvent> for TextEditor {}

impl Focusable for TextEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextEditor {
    pub fn new(
        opts: EditorOpts,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut e = Self {
            focus: cx.focus_handle(),
            text: String::new(),
            line_starts: vec![0],
            sel: 0..0,
            reversed: false,
            marked: None,
            opts,
            placeholder: placeholder.into(),
            scroll_y: px(0.),
            autoscroll: false,
            goal_x: None,
            selecting: false,
            undo: vec![],
            redo: vec![],
            diagnostics: vec![],
            highlight_line: None,
            text_bounds: None,
            visible: vec![],
        };
        e.reindex();
        e
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replace all text from outside (not an edit: no `Changed` event). Keeps the cursor near
    /// where it was.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let mut text: String = text.into();
        if !self.opts.multiline {
            text = text.replace('\n', " ");
        }
        if text == self.text {
            return;
        }
        let cur = self.cursor().min(text.len());
        let cur = floor_boundary(&text, cur);
        self.text = text;
        self.sel = cur..cur;
        self.marked = None;
        self.reindex();
        cx.notify();
    }

    pub fn set_diagnostics(
        &mut self,
        diags: Vec<(Range<usize>, Severity)>,
        cx: &mut Context<Self>,
    ) {
        self.diagnostics = diags;
        cx.notify();
    }

    /// Put the cursor at the start of a 1-based line (and column) and scroll it into view.
    pub fn go_to_line(&mut self, line: usize, col: usize, cx: &mut Context<Self>) {
        let li = line.saturating_sub(1).min(self.line_starts.len() - 1);
        let (s, e) = self.line_range(li);
        let off = floor_boundary(&self.text, (s + col.saturating_sub(1)).min(e));
        self.sel = off..off;
        self.reversed = false;
        self.highlight_line = Some(li + 1);
        self.autoscroll = true;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
        self.undo.clear();
        self.redo.clear();
    }

    // ---- indexing helpers -------------------------------------------------------------------

    fn reindex(&mut self) {
        self.line_starts.clear();
        self.line_starts.push(0);
        for (i, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                self.line_starts.push(i + 1);
            }
        }
    }

    fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Byte range of line `li` (0-based), excluding the newline.
    fn line_range(&self, li: usize) -> (usize, usize) {
        let s = self.line_starts[li];
        let e = self
            .line_starts
            .get(li + 1)
            .map(|n| n - 1)
            .unwrap_or(self.text.len());
        (s, e)
    }

    fn line_of(&self, off: usize) -> usize {
        match self.line_starts.binary_search(&off) {
            Ok(i) => i,
            Err(i) => i - 1,
        }
    }

    /// 1-based line of the cursor (self-test and status use).
    pub fn cursor_line(&self) -> usize {
        self.line_of(self.cursor()) + 1
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.sel.start
        } else {
            self.sel.end
        }
    }

    fn lh(&self) -> Pixels {
        px(self.opts.line_height)
    }

    fn prev_boundary(&self, off: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .rev()
            .find_map(|(i, _)| (i < off).then_some(i))
            .unwrap_or(0)
    }

    fn next_boundary(&self, off: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .find_map(|(i, _)| (i > off).then_some(i))
            .unwrap_or(self.text.len())
    }

    /// x of a byte offset within its line, using the last shaped layout when available, else an
    /// estimate from the monospace advance.
    fn x_of(&self, off: usize) -> Pixels {
        let li = self.line_of(off);
        let (s, _) = self.line_range(li);
        if let Some((_, line)) = self.visible.iter().find(|(l, _)| *l == li) {
            return line.x_for_index(off - s);
        }
        px(self.opts.font_size * 0.6) * (self.text[s..off].chars().count() as f32)
    }

    fn offset_at_x(&self, li: usize, x: Pixels) -> usize {
        let (s, e) = self.line_range(li);
        if let Some((_, line)) = self.visible.iter().find(|(l, _)| *l == li) {
            return s + line.closest_index_for_x(x).min(e - s);
        }
        let adv = self.opts.font_size * 0.6;
        let n = (f32::from(x) / adv).round().max(0.0) as usize;
        self.text[s..e]
            .char_indices()
            .nth(n)
            .map(|(i, _)| s + i)
            .unwrap_or(e)
    }

    fn index_for_point(&self, p: Point<Pixels>) -> usize {
        let Some(b) = self.text_bounds else { return 0 };
        let rel_y = p.y - b.top() + self.scroll_y;
        let li = if rel_y < px(0.) {
            0
        } else {
            ((f32::from(rel_y) / self.opts.line_height) as usize).min(self.line_count() - 1)
        };
        self.offset_at_x(li, (p.x - b.left()).max(px(0.)))
    }

    // ---- editing ---------------------------------------------------------------------------

    fn push_undo(&mut self) {
        self.undo.push((self.text.clone(), self.sel.clone()));
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn replace(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) {
        let new = if self.opts.multiline {
            new.to_string()
        } else {
            new.replace('\n', " ")
        };
        self.push_undo();
        self.text.replace_range(range.clone(), &new);
        let c = range.start + new.len();
        self.sel = c..c;
        self.reversed = false;
        self.marked = None;
        self.goal_x = None;
        self.autoscroll = true;
        self.reindex();
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn move_to(&mut self, off: usize, cx: &mut Context<Self>) {
        self.sel = off..off;
        self.reversed = false;
        self.autoscroll = true;
        cx.notify();
    }

    fn select_to(&mut self, off: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.sel.start = off;
        } else {
            self.sel.end = off;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        self.autoscroll = true;
        cx.notify();
    }

    fn vertical(&mut self, delta: isize, select: bool, cx: &mut Context<Self>) {
        let cur = self.cursor();
        let li = self.line_of(cur);
        let x = self.goal_x.unwrap_or_else(|| self.x_of(cur));
        let target = li as isize + delta;
        let off = if target < 0 {
            0
        } else if target as usize >= self.line_count() {
            self.text.len()
        } else {
            self.offset_at_x(target as usize, x)
        };
        if select {
            self.select_to(off, cx)
        } else {
            self.move_to(off, cx)
        }
        self.goal_x = Some(x);
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let p = self.prev_boundary(self.cursor());
            if p == self.cursor() {
                return;
            }
            self.replace(p..self.cursor(), "", cx);
        } else {
            self.replace(self.sel.clone(), "", cx);
        }
    }
    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let n = self.next_boundary(self.cursor());
            if n == self.cursor() {
                return;
            }
            self.replace(self.cursor()..n, "", cx);
        } else {
            self.replace(self.sel.clone(), "", cx);
        }
    }
    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let o = if self.sel.is_empty() {
            self.prev_boundary(self.cursor())
        } else {
            self.sel.start
        };
        self.move_to(o, cx);
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let o = if self.sel.is_empty() {
            self.next_boundary(self.cursor())
        } else {
            self.sel.end
        };
        self.move_to(o, cx);
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, false, cx);
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, false, cx);
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.prev_boundary(self.cursor()), cx);
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.next_boundary(self.cursor()), cx);
    }
    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, true, cx);
    }
    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, true, cx);
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let (s, _) = self.line_range(self.line_of(self.cursor()));
        self.move_to(s, cx);
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let (_, e) = self.line_range(self.line_of(self.cursor()));
        self.move_to(e, cx);
    }
    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        let (s, _) = self.line_range(self.line_of(self.cursor()));
        self.select_to(s, cx);
    }
    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        let (_, e) = self.line_range(self.line_of(self.cursor()));
        self.select_to(e, cx);
    }
    fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }
    fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.text.len(), cx);
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.sel = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.replace(self.sel.clone(), &t.replace("\r\n", "\n"), cx);
        }
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.text[self.sel.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.text[self.sel.clone()].to_string(),
            ));
            self.replace(self.sel.clone(), "", cx);
        }
    }
    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        if self.opts.submit_on_enter {
            cx.emit(EditorEvent::Submit);
            return;
        }
        self.insert_newline(cx);
    }
    fn shift_newline(&mut self, _: &ShiftNewline, _: &mut Window, cx: &mut Context<Self>) {
        if self.opts.multiline {
            self.insert_newline(cx);
        } else {
            cx.emit(EditorEvent::Submit);
        }
    }
    fn insert_newline(&mut self, cx: &mut Context<Self>) {
        if !self.opts.multiline {
            return;
        }
        // Auto-indent like the current line, plus one level after an opening bracket.
        let (s, _) = self.line_range(self.line_of(self.sel.start));
        let line = &self.text[s..self.sel.start];
        let mut indent: String = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        if line.trim_end().ends_with(['{', '(', '[']) {
            indent.push_str("    ");
        }
        self.replace(self.sel.clone(), &format!("\n{indent}"), cx);
    }
    fn tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.opts.multiline {
            self.replace(self.sel.clone(), "    ", cx);
        } else {
            window.focus_next(cx);
        }
    }
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((t, s)) = self.undo.pop() {
            self.redo
                .push((std::mem::replace(&mut self.text, t), self.sel.clone()));
            self.sel = s.start.min(self.text.len())..s.end.min(self.text.len());
            self.reindex();
            self.autoscroll = true;
            cx.emit(EditorEvent::Changed);
            cx.notify();
        }
    }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((t, s)) = self.redo.pop() {
            self.undo
                .push((std::mem::replace(&mut self.text, t), self.sel.clone()));
            self.sel = s.start.min(self.text.len())..s.end.min(self.text.len());
            self.reindex();
            self.autoscroll = true;
            cx.emit(EditorEvent::Changed);
            cx.notify();
        }
    }
    fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::Cancel);
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selecting = true;
        self.goal_x = None;
        self.highlight_line = None;
        let off = self.index_for_point(ev.position);
        if ev.modifiers.shift {
            self.select_to(off, cx);
        } else if ev.click_count >= 2 {
            // Select the word under the cursor.
            let (s, e) = self.line_range(self.line_of(off));
            let mut ws = s;
            let mut we = e;
            for (i, w) in self.text[s..e].split_word_bound_indices() {
                if s + i <= off && off <= s + i + w.len() {
                    ws = s + i;
                    we = s + i + w.len();
                    break;
                }
            }
            if ev.click_count >= 3 {
                ws = s;
                we = e;
            }
            self.sel = ws..we;
            self.reversed = false;
            cx.notify();
        } else {
            self.move_to(off, cx);
        }
    }
    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }
    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && ev.dragging() {
            let off = self.index_for_point(ev.position);
            self.select_to(off, cx);
        }
    }
    fn on_scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.opts.multiline {
            return;
        }
        let d = ev.delta.pixel_delta(self.lh());
        self.scroll_y = (self.scroll_y - d.y).max(px(0.));
        cx.notify();
    }

    // ---- utf16 mapping ---------------------------------------------------------------------

    fn from_utf16(&self, off: usize) -> usize {
        let (mut u8o, mut u16o) = (0, 0);
        for ch in self.text.chars() {
            if u16o >= off {
                break;
            }
            u16o += ch.len_utf16();
            u8o += ch.len_utf8();
        }
        u8o
    }
    fn to_utf16(&self, off: usize) -> usize {
        let (mut u8o, mut u16o) = (0, 0);
        for ch in self.text.chars() {
            if u8o >= off {
                break;
            }
            u8o += ch.len_utf8();
            u16o += ch.len_utf16();
        }
        u16o
    }
    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.from_utf16(r.start)..self.from_utf16(r.end)
    }
    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.to_utf16(r.start)..self.to_utf16(r.end)
    }

    // ---- styling ---------------------------------------------------------------------------

    /// Text runs for one line: syntax colours plus diagnostic squiggles.
    fn runs_for_line(&self, li: usize, font: &gpui::Font) -> Vec<TextRun> {
        let (s, e) = self.line_range(li);
        let line = &self.text[s..e];
        if line.is_empty() {
            return vec![];
        }
        let mut colors: Vec<Hsla> = vec![Theme::syn_plain(); line.len()];
        if self.opts.highlight {
            highlight(line, &mut colors);
        } else {
            colors.fill(Theme::text().into());
        }
        let mut under: Vec<Option<Hsla>> = vec![None; line.len()];
        for (r, sev) in &self.diagnostics {
            let (a, b) = (r.start.max(s), r.end.max(r.start + 1).min(e));
            if a >= b {
                // Zero-width or end-of-line span on this line: mark the last char.
                if r.start >= s
                    && r.start <= e
                    && !line.is_empty()
                    && self.line_of(r.start.min(self.text.len())) == li
                {
                    let i = floor_boundary(line, (r.start - s).min(line.len() - 1));
                    under[i] = Some(sev_color(*sev));
                }
                continue;
            }
            for u in &mut under[a - s..b - s] {
                *u = Some(sev_color(*sev));
            }
        }
        let mut runs: Vec<TextRun> = vec![];
        let mut start = 0;
        let chars: Vec<usize> = line
            .char_indices()
            .map(|(i, _)| i)
            .chain([line.len()])
            .collect();
        for w in chars.windows(2) {
            let (i, j) = (w[0], w[1]);
            let same = runs.last().is_some()
                && start < i
                && colors[i] == colors[start]
                && under[i] == under[start];
            if same {
                runs.last_mut().unwrap().len += j - i;
            } else {
                start = i;
                runs.push(TextRun {
                    len: j - i,
                    font: font.clone(),
                    color: colors[i],
                    background_color: None,
                    underline: under[i].map(|c| UnderlineStyle {
                        color: Some(c),
                        thickness: px(1.),
                        wavy: true,
                    }),
                    strikethrough: None,
                });
            }
        }
        runs
    }
}

fn sev_color(s: Severity) -> Hsla {
    match s {
        Severity::Error => Theme::error().into(),
        Severity::Warning => Theme::warning().into(),
        Severity::Info => Theme::info().into(),
    }
}

fn floor_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

const KEYWORDS: &[&str] = &[
    "unit", "param", "let", "fn", "part", "drawing", "sketch", "if", "then", "else", "for", "in",
    "and", "or", "not", "true", "false", "step", "view", "section", "note", "mm", "cm", "m", "ft",
];

/// Very small Pmod tokenizer for colouring one line.
fn highlight(line: &str, colors: &mut [Hsla]) {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            colors[i..].fill(Theme::syn_comment());
            return;
        }
        if c == b'"' {
            let mut j = i + 1;
            while j < b.len() && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            let j = (j + 1).min(b.len());
            colors[i..j].fill(Theme::syn_string());
            i = j;
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'.' || b[j] == b'_') {
                if b[j] == b'.' && b.get(j + 1) == Some(&b'.') {
                    break;
                }
                j += 1;
            }
            colors[i..j].fill(Theme::syn_number());
            i = j;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                j += 1;
            }
            let word = &line[i..j];
            let mut k = j;
            while k < b.len() && b[k] == b' ' {
                k += 1;
            }
            let col = if KEYWORDS.contains(&word)
                && word != "m"
                && word != "ft"
                && word != "mm"
                && word != "cm"
            {
                Theme::syn_keyword()
            } else if b.get(k) == Some(&b'(') {
                Theme::syn_call()
            } else if i > 0
                && (word == "mm" || word == "cm" || word == "m" || word == "ft")
                && b[i - 1] == b' '
                && line[..i].trim_end().ends_with("unit")
            {
                Theme::syn_keyword()
            } else {
                Theme::syn_plain()
            };
            colors[i..j].fill(col);
            i = j;
            continue;
        }
        if c >= 0x80 {
            // Multi-byte char: keep plain, skip its bytes.
            let n = line[i..]
                .chars()
                .next()
                .map(|ch| ch.len_utf8())
                .unwrap_or(1);
            i += n;
            continue;
        }
        if b"|>+-*/%^=<>!&".contains(&c) {
            colors[i] = Theme::syn_keyword();
        }
        i += 1;
    }
}

impl EntityInputHandler for TextEditor {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&r);
        actual.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.sel),
            reversed: self.reversed,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        self.sel = self.range_from_utf16(&r);
        self.reversed = false;
        cx.notify();
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        new: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = r
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or(self.sel.clone());
        self.replace(range, new, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        new: &str,
        new_sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = r
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or(self.sel.clone());
        self.text.replace_range(range.clone(), new);
        self.reindex();
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        let ins16 = self.to_utf16(range.start);
        let n16 = new.encode_utf16().count();
        self.sel = new_sel
            .map(|s| self.range_from_utf16(&(ins16 + s.start.min(n16)..ins16 + s.end.min(n16))))
            .unwrap_or(range.start + new.len()..range.start + new.len());
        self.reversed = false;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let tb = self.text_bounds?;
        let range = self.range_from_utf16(&r);
        let li = self.line_of(range.start);
        let y = tb.top() + self.lh() * li as f32 - self.scroll_y;
        Some(Bounds::from_corners(
            point(tb.left() + self.x_of(range.start), y),
            point(
                tb.left() + self.x_of(range.end.max(range.start)),
                y + self.lh(),
            ),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.to_utf16(self.index_for_point(p)))
    }
}

impl Render for TextEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = match self.opts.max_rows {
            Some(m) => self.line_count().clamp(1, m),
            None => 0,
        };
        let pad = if self.opts.line_numbers { 0. } else { 6. };
        gpui::div()
            .id("text-editor")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::shift_newline))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::escape))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll(cx.listener(Self::on_scroll))
            .when(self.opts.max_rows.is_none(), |d| d.size_full())
            .when(self.opts.max_rows.is_some(), |d| {
                d.w_full()
                    .h(px(self.opts.line_height * rows as f32 + 2. * pad))
            })
            .px(px(pad))
            .py(px(pad))
            .text_size(px(self.opts.font_size))
            .when(self.opts.highlight, |d| d.font_family(Theme::mono_font()))
            .child(EditorElement {
                editor: cx.entity(),
            })
    }
}

struct EditorElement {
    editor: Entity<TextEditor>,
}

struct Prepaint {
    gutter: Vec<(Point<Pixels>, ShapedLine)>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    quads: Vec<gpui::PaintQuad>,
    cursor: Option<gpui::PaintQuad>,
    text_bounds: Bounds<Pixels>,
    gutter_bounds: Option<Bounds<Pixels>>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let style = window.text_style();
        let font = style.font();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let focused = self.editor.read(cx).focus.is_focused(window);

        // Gutter width from the digit count.
        let (line_numbers, n_lines, lh) = {
            let e = self.editor.read(cx);
            (e.opts.line_numbers, e.line_count(), e.lh())
        };
        let gutter_w = if line_numbers {
            px(12. + 8. * (n_lines.to_string().len().max(2) as f32) + 10.)
        } else {
            px(0.)
        };
        let text_bounds = Bounds::new(
            point(
                bounds.left() + gutter_w + if line_numbers { px(8.) } else { px(0.) },
                bounds.top(),
            ),
            size(bounds.size.width - gutter_w, bounds.size.height),
        );

        // Autoscroll to keep the cursor visible.
        self.editor.update(cx, |e, _| {
            let max_scroll = (lh * e.line_count() as f32 - bounds.size.height + lh).max(px(0.));
            if e.autoscroll {
                let cy = lh * e.line_of(e.cursor()) as f32;
                if cy < e.scroll_y {
                    e.scroll_y = cy;
                } else if cy + lh > e.scroll_y + bounds.size.height {
                    e.scroll_y = cy + lh - bounds.size.height;
                }
                e.autoscroll = false;
            }
            e.scroll_y = e.scroll_y.clamp(px(0.), max_scroll);
            if !e.opts.multiline {
                e.scroll_y = px(0.);
            }
        });

        let e = self.editor.read(cx);
        let first = (f32::from(e.scroll_y) / f32::from(lh)).floor() as usize;
        let rows = (f32::from(bounds.size.height) / f32::from(lh)).ceil() as usize + 1;
        let last = (first + rows).min(e.line_count());
        let mut lines = vec![];
        let mut gutter = vec![];
        let mut quads = vec![];
        let mut visible = vec![];
        let cur = e.cursor();
        let cur_line = e.line_of(cur);
        let mut cursor = None;

        if e.text.is_empty() && !e.placeholder.is_empty() {
            let run = TextRun {
                len: e.placeholder.len(),
                font: font.clone(),
                color: Theme::text_faint().into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped =
                window
                    .text_system()
                    .shape_line(e.placeholder.clone(), font_size, &[run], None);
            lines.push((text_bounds.origin, shaped));
        }

        for li in first..last {
            let y = text_bounds.top() + lh * li as f32 - e.scroll_y;
            let (s, end) = e.line_range(li);
            if e.highlight_line == Some(li + 1)
                || (focused && li == cur_line && e.opts.line_numbers && e.sel.is_empty())
            {
                quads.push(fill(
                    Bounds::new(point(bounds.left(), y), size(bounds.size.width, lh)),
                    gpui::rgba(0xffffff08),
                ));
            }
            let runs = e.runs_for_line(li, &font);
            let shaped = if !(e.text.is_empty() && !e.placeholder.is_empty()) {
                window.text_system().shape_line(
                    SharedString::from(e.text[s..end].to_string()),
                    font_size,
                    &runs,
                    None,
                )
            } else {
                ShapedLine::default()
            };
            // Selection.
            if !e.sel.is_empty() && e.sel.start <= end && e.sel.end >= s {
                let a = e.sel.start.max(s) - s;
                let b = e.sel.end.min(end) - s;
                let x0 = shaped.x_for_index(a);
                let mut x1 = shaped.x_for_index(b);
                if e.sel.end > end {
                    x1 += px(6.);
                }
                quads.push(fill(
                    Bounds::from_corners(
                        point(text_bounds.left() + x0, y),
                        point(text_bounds.left() + x1, y + lh),
                    ),
                    Theme::selection(),
                ));
            }
            if li == cur_line && e.sel.is_empty() && focused {
                let x = shaped.x_for_index(cur - s);
                cursor = Some(fill(
                    Bounds::new(
                        point(text_bounds.left() + x, y + px(1.)),
                        size(px(1.5), lh - px(2.)),
                    ),
                    Theme::accent(),
                ));
            }
            if line_numbers {
                let num = SharedString::from(format!("{}", li + 1));
                let has_err = e
                    .diagnostics
                    .iter()
                    .find(|(r, _)| e.line_of(r.start.min(e.text.len())) == li)
                    .map(|(_, s)| *s);
                let color: Hsla = match has_err {
                    Some(sv) => sev_color(sv),
                    None if li == cur_line => Theme::text_muted().into(),
                    None => Theme::text_faint().into(),
                };
                let run = TextRun {
                    len: num.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let g = window
                    .text_system()
                    .shape_line(num, font_size, &[run], None);
                let gx = bounds.left() + gutter_w - g.width() - px(10.);
                gutter.push((point(gx, y), g));
            }
            visible.push((li, shaped.clone()));
            lines.push((point(text_bounds.left(), y), shaped));
        }
        if cursor.is_none() && focused && e.text.is_empty() {
            cursor = Some(fill(
                Bounds::new(
                    point(text_bounds.left(), text_bounds.top() + px(1.)),
                    size(px(1.5), lh - px(2.)),
                ),
                Theme::accent(),
            ));
        }
        let gutter_bounds =
            line_numbers.then(|| Bounds::new(bounds.origin, size(gutter_w, bounds.size.height)));
        self.editor.update(cx, |e, _| {
            e.visible = visible;
            e.text_bounds = Some(text_bounds);
        });
        Prepaint {
            gutter,
            lines,
            quads,
            cursor,
            text_bounds,
            gutter_bounds,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        pp: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        let lh = self.editor.read(cx).lh();
        window.handle_input(
            &focus,
            ElementInputHandler::new(pp.text_bounds, self.editor.clone()),
            cx,
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(gb) = pp.gutter_bounds {
                window.paint_quad(fill(gb, Theme::panel()));
            }
            for q in pp.quads.drain(..) {
                window.paint_quad(q);
            }
            for (o, g) in &pp.gutter {
                let _ = g.paint(*o, lh, gpui::TextAlign::Left, None, window, cx);
            }
            for (o, l) in &pp.lines {
                let _ = l.paint(*o, lh, gpui::TextAlign::Left, None, window, cx);
            }
            if let Some(c) = pp.cursor.take() {
                window.paint_quad(c);
            }
        });
    }
}
