use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, AvailableSpace, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, GlobalElementId, ImageFormat, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render, ScrollHandle, SharedString,
    Style, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, hsla,
    point, prelude::*, px, relative, rgb, rgba, size,
};
use unicode_segmentation::UnicodeSegmentation;
use wireloom_ui_common::{
    MD_CODE_BG, extract_image_path_from_text, save_clipboard_image_bytes, tokenize_code,
};

actions!(
    wl_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        Submit,
        Newline,
    ]
);

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub enum ImeInputEvent {
    Submit(String),
    BlockedSubmitDuringPreedit,
    Preedit(String),
    Commit(String),
    ContextMenu(Point<Pixels>),
    PastedImage(String),
    VisualLinesChanged(usize),
}

const MAX_UNDO_HISTORY: usize = 128;
const COALESCE_WINDOW: Duration = Duration::from_millis(700);

#[derive(Clone, Debug, PartialEq, Eq)]
struct EditSnapshot {
    content: SharedString,
    selected_range: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LastEditOp {
    None,
    Insert,
    Delete,
    Other,
}

struct WrappedParaLayout {
    byte_range: Range<usize>,
    y_offset: Pixels,
    height: Pixels,
    wrapped: WrappedLine,
}

pub struct ImeInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    multiline: bool,
    read_only: bool,
    monospace: bool,
    code_lang: Option<String>,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_paras: Vec<WrappedParaLayout>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Pixels,
    last_visual_lines: usize,
    multiline_max_h: f32,
    multiline_fixed_h: Option<f32>,
    right_inset_for_overlay: f32,
    scroll_handle: ScrollHandle,
    scroll_to_caret: bool,
    is_selecting: bool,
    undo_stack: Vec<EditSnapshot>,
    redo_stack: Vec<EditSnapshot>,
    last_edit_op: LastEditOp,
    last_edit_time: Option<Instant>,
    theme_bg_rgb: u32,
    theme_border_rgb: u32,
    theme_focus_rgb: u32,
    theme_code_bg_rgb: u32,
}

impl EventEmitter<ImeInputEvent> for ImeInput {}

impl ImeInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self::new_configured(placeholder, false, false, false, cx)
    }

    pub fn new_multiline(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self::new_configured(placeholder, true, false, false, cx)
    }

    pub fn new_readonly(
        text: impl Into<SharedString>,
        monospace: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut s = Self::new_configured("", true, true, monospace, cx);
        s.content = text.into();
        s
    }

    pub fn new_readonly_code(
        text: impl Into<SharedString>,
        lang: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut s = Self::new_configured("", true, true, true, cx);
        s.content = text.into();
        s.code_lang = Some(lang);
        s
    }

    fn new_configured(
        placeholder: impl Into<SharedString>,
        multiline: bool,
        read_only: bool,
        monospace: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.into(),
            multiline,
            read_only,
            monospace,
            code_lang: None,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_paras: Vec::new(),
            last_bounds: None,
            last_line_height: px(20.0),
            last_visual_lines: 1,
            multiline_max_h: 134.0,
            multiline_fixed_h: None,
            right_inset_for_overlay: 0.0,
            scroll_handle: ScrollHandle::new(),
            scroll_to_caret: false,
            is_selecting: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            last_edit_op: LastEditOp::None,
            last_edit_time: None,
            theme_bg_rgb: 0x1E1E24,
            theme_border_rgb: 0x2A2A32,
            theme_focus_rgb: 0x6A6E7A,
            theme_code_bg_rgb: MD_CODE_BG,
        }
    }

    pub fn set_theme_colors(&mut self, bg: u32, border: u32, focus: u32, code_bg: u32) {
        self.theme_bg_rgb = bg;
        self.theme_border_rgb = border;
        self.theme_focus_rgb = focus;
        self.theme_code_bg_rgb = code_bg;
    }

    fn wrap_enabled(&self) -> bool {
        self.multiline || self.read_only
    }

    pub fn text(&self) -> &str {
        self.content.as_ref()
    }

    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub fn visual_line_count(&self) -> usize {
        if self.content.is_empty() {
            1
        } else {
            self.last_visual_lines.max(self.content.split('\n').count())
        }
    }

    pub fn set_composer_bounds(
        &mut self,
        max_total_h: f32,
        expanded_total_h: Option<f32>,
        reserve_top_right: bool,
    ) {
        // Outer container has py(7) * 2 + border(1) * 2 = 16px vertical chrome.
        self.multiline_max_h = (max_total_h - 16.0).max(20.0);
        self.multiline_fixed_h = expanded_total_h.map(|h| (h - 16.0).max(120.0));
        self.right_inset_for_overlay = if reserve_top_right { 26.0 } else { 0.0 };
    }

    pub fn selected_text(&self) -> Option<String> {
        if self.selected_range.is_empty() {
            return None;
        }
        let end = self.selected_range.end.min(self.content.len());
        let start = self.selected_range.start.min(end);
        (start < end).then(|| self.content[start..end].to_string())
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn clear(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.content = "".into();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_visual_lines = 1;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_edit_op = LastEditOp::None;
        self.last_edit_time = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    pub fn set_text(
        &mut self,
        text: impl Into<SharedString>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let s: SharedString = text.into();
        let end = s.len();
        self.content = s;
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_edit_op = LastEditOp::None;
        self.last_edit_time = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn record_undo_snapshot(&mut self, op: LastEditOp, force_boundary: bool) {
        if self.read_only {
            return;
        }
        let now = Instant::now();
        let can_coalesce = !force_boundary
            && op != LastEditOp::Other
            && op == self.last_edit_op
            && self
                .last_edit_time
                .is_some_and(|t| now.saturating_duration_since(t) <= COALESCE_WINDOW)
            && !self.undo_stack.is_empty();

        if !can_coalesce {
            let snap = EditSnapshot {
                content: self.content.clone(),
                selected_range: self.selected_range.clone(),
            };
            if self.undo_stack.last() != Some(&snap) {
                self.undo_stack.push(snap);
                if self.undo_stack.len() > MAX_UNDO_HISTORY {
                    self.undo_stack.remove(0);
                }
            }
        }
        self.redo_stack.clear();
        self.last_edit_op = op;
        self.last_edit_time = Some(now);
    }

    pub fn undo_edit(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.read_only {
            return false;
        }
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(EditSnapshot {
            content: self.content.clone(),
            selected_range: self.selected_range.clone(),
        });
        if self.redo_stack.len() > MAX_UNDO_HISTORY {
            self.redo_stack.remove(0);
        }
        let len = prev.content.len();
        self.content = prev.content;
        self.selected_range = prev.selected_range.start.min(len)..prev.selected_range.end.min(len);
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_edit_op = LastEditOp::None;
        self.last_edit_time = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
        true
    }

    pub fn redo_edit(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.read_only {
            return false;
        }
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(EditSnapshot {
            content: self.content.clone(),
            selected_range: self.selected_range.clone(),
        });
        if self.undo_stack.len() > MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        let len = next.content.len();
        self.content = next.content;
        self.selected_range = next.selected_range.start.min(len)..next.selected_range.end.min(len);
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_edit_op = LastEditOp::None;
        self.last_edit_time = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
        true
    }

    pub fn copy_selected_or_all(&self, cx: &mut Context<Self>) -> bool {
        let txt = self
            .selected_text()
            .unwrap_or_else(|| self.content.to_string());
        if txt.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(txt));
        true
    }

    pub fn cut_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.read_only || self.selected_range.is_empty() {
            return false;
        }
        if let Some(sel) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(sel));
            self.record_undo_snapshot(LastEditOp::Other, true);
            self.replace_text_in_range_inner(None, "", false, window, cx);
            return true;
        }
        false
    }

    pub fn paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(item) = cx.read_from_clipboard() {
            // 1. Existing local files copied from Explorer/file manager -> pass through untouched!
            for entry in item.entries() {
                if let ClipboardEntry::ExternalPaths(paths) = entry {
                    for p in paths.paths() {
                        if let Some(s) = p.to_str()
                            && let Some(img_path) = extract_image_path_from_text(s)
                        {
                            cx.emit(ImeInputEvent::PastedImage(img_path));
                            return;
                        }
                    }
                }
            }
            // 2. Raw clipboard bitmap/screenshot stream -> encode lossless JXL on background pool!
            for entry in item.entries() {
                if let ClipboardEntry::Image(img) = entry {
                    let ext: &'static str = match img.format {
                        ImageFormat::Jpeg => "jpg",
                        ImageFormat::Webp => "webp",
                        ImageFormat::Gif => "gif",
                        ImageFormat::Bmp => "bmp",
                        _ => "png",
                    };
                    let raw_bytes = img.bytes.clone();
                    cx.spawn(async move |this, cx| {
                        let encoded = cx
                            .background_executor()
                            .spawn(async move { save_clipboard_image_bytes(&raw_bytes, ext) })
                            .await;
                        if let Some(path) = encoded {
                            let _ = this.update(cx, |_, cx| {
                                cx.emit(ImeInputEvent::PastedImage(path));
                            });
                        }
                    })
                    .detach();
                    return;
                }
            }
            if let Some(text) = item.text() {
                if self.multiline
                    && let Some(img_path) = extract_image_path_from_text(&text)
                {
                    cx.emit(ImeInputEvent::PastedImage(img_path));
                    return;
                }
                let cleaned = if self.multiline {
                    text.replace("\r\n", "\n").replace('\r', "\n")
                } else {
                    text.replace(['\r', '\n'], " ")
                };
                self.record_undo_snapshot(LastEditOp::Other, true);
                self.replace_text_in_range_inner(None, &cleaned, false, window, cx);
            }
        }
    }

    pub fn select_all_text(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.undo_edit(window, cx);
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.redo_edit(window, cx);
    }

    fn submit(&mut self, _: &Submit, _window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.marked_range.is_some() {
            cx.emit(ImeInputEvent::BlockedSubmitDuringPreedit);
            return;
        }
        cx.emit(ImeInputEvent::Submit(self.content.to_string()));
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only || !self.multiline {
            return;
        }
        if self.marked_range.is_some() {
            return;
        }
        self.record_undo_snapshot(LastEditOp::Other, true);
        self.replace_text_in_range_inner(None, "\n", false, window, cx);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx);
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx);
        }
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1, window, cx);
    }

    fn move_vertical(&mut self, delta: isize, window: &Window, cx: &mut Context<Self>) {
        if !self.wrap_enabled() || self.last_paras.is_empty() {
            return;
        }
        let Some(bounds) = self.last_bounds else {
            return;
        };
        let lh = self.last_line_height;
        let cursor = self.cursor_offset();
        let Some(pos) = self.visual_position_for_offset(cursor) else {
            return;
        };
        let target_y = bounds.top() + pos.y + lh * (delta as f32) + lh * 0.5;
        let target_x = bounds.left() + pos.x;
        let new_off = self.index_for_mouse_position(point(target_x, target_y));
        self.move_to(new_off, window, cx);
    }

    fn visual_position_for_offset(&self, offset: usize) -> Option<Point<Pixels>> {
        let lh = self.last_line_height;
        for para in &self.last_paras {
            if offset >= para.byte_range.start && offset <= para.byte_range.end {
                let local = offset - para.byte_range.start;
                if let Some(p) = para.wrapped.position_for_index(local, lh) {
                    return Some(point(p.x, para.y_offset + p.y));
                }
            }
        }
        None
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(window, cx);
    }

    fn line_edge_offset(&self, cursor: usize, to_end: bool) -> usize {
        let cur = cursor.min(self.content.len());
        if let Some(para) = self
            .last_paras
            .iter()
            .find(|p| cur >= p.byte_range.start && cur <= p.byte_range.end)
        {
            let local = cur - para.byte_range.start;
            let rows = wrapped_visual_rows(&para.wrapped);
            let total = rows.len();
            for (idx, (row_range, _, _)) in rows.into_iter().enumerate() {
                let is_last = idx + 1 == total;
                let in_row = if is_last {
                    local >= row_range.start && local <= row_range.end
                } else {
                    local >= row_range.start && local < row_range.end
                };
                if in_row {
                    let target_local = if to_end { row_range.end } else { row_range.start };
                    return (para.byte_range.start + target_local).min(para.byte_range.end);
                }
            }
            return if to_end {
                para.byte_range.end
            } else {
                para.byte_range.start
            };
        }
        // Fallback before first layout: current logical `\n`-delimited line
        if to_end {
            self.content[cur..]
                .find('\n')
                .map(|rel| cur + rel)
                .unwrap_or(self.content.len())
        } else {
            self.content[..cur]
                .rfind('\n')
                .map(|idx| idx + 1)
                .unwrap_or(0)
        }
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.line_edge_offset(self.cursor_offset(), false);
        self.move_to(target, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.line_edge_offset(self.cursor_offset(), true);
        self.move_to(target, window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.line_edge_offset(self.cursor_offset(), false);
        self.select_to(target, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.line_edge_offset(self.cursor_offset(), true);
        self.select_to(target, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let had_selection = !self.selected_range.is_empty();
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.record_undo_snapshot(LastEditOp::Delete, false);
            self.select_to(prev, window, cx);
        } else {
            self.record_undo_snapshot(LastEditOp::Delete, had_selection);
        }
        self.replace_text_in_range_inner(None, "", false, window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let had_selection = !self.selected_range.is_empty();
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.record_undo_snapshot(LastEditOp::Delete, false);
            self.select_to(next, window, cx);
        } else {
            self.record_undo_snapshot(LastEditOp::Delete, had_selection);
        }
        self.replace_text_in_range_inner(None, "", false, window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(window, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(sel));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.cut_selected(window, cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.focus(&self.focus_handle, cx);
        if event.click_count >= 2 {
            self.select_all_text(window, cx);
        } else if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Read-only chat message text/code blocks let right-click bubble up to the message
        // bubble's context menu (Copy / Copy Message / Copy Code / Reply / Edit / Delete).
        if self.read_only {
            return;
        }
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        cx.emit(ImeInputEvent::ContextMenu(event.position));
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        let off = offset.min(self.content.len());
        self.selected_range = off..off;
        self.selection_reversed = false;
        self.scroll_to_caret = true;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() || self.last_paras.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds.as_ref() else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        let rel_y = position.y - bounds.top();
        let rel_x = (position.x - bounds.left()).max(px(0.0));
        let lh = self.last_line_height;

        let para = self
            .last_paras
            .iter()
            .find(|p| rel_y < p.y_offset + p.height)
            .unwrap_or_else(|| self.last_paras.last().expect("non-empty paras"));

        let local_y = (rel_y - para.y_offset).max(px(0.0)).min((para.height - px(0.5)).max(px(0.0)));
        let local_idx = match para
            .wrapped
            .closest_index_for_position(point(rel_x, local_y), lh)
        {
            Ok(ix) | Err(ix) => ix,
        };
        (para.byte_range.start + local_idx).min(para.byte_range.end)
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        let offset = offset.min(self.content.len());
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn replace_text_in_range_inner(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        record_undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        if record_undo {
            let force = !self.selected_range.is_empty()
                || self.marked_range.is_some()
                || new_text.chars().count() > 1
                || new_text.contains(char::is_whitespace);
            let op = if new_text.is_empty() {
                LastEditOp::Delete
            } else {
                LastEditOp::Insert
            };
            self.record_undo_snapshot(op, force);
        }
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_to_caret = true;
        if !new_text.is_empty() {
            cx.emit(ImeInputEvent::Commit(new_text.to_string()));
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
}

impl EntityInputHandler for ImeInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range_inner(range_utf16, new_text, true, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        // Snapshot once at the start of an IME composition session so Ctrl+Z cleanly undoes it.
        if self.marked_range.is_none() && !new_text.is_empty() {
            self.record_undo_snapshot(LastEditOp::Other, true);
        }
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
            cx.emit(ImeInputEvent::Preedit(new_text.to_string()));
        } else {
            self.marked_range = None;
        }
        let ins_start = self.offset_to_utf16(range.start);
        let ins_len = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|sel| {
                self.range_from_utf16(
                    &(ins_start + sel.start.min(ins_len)..ins_start + sel.end.min(ins_len)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let lh = self.last_line_height;
        for para in &self.last_paras {
            if range.start >= para.byte_range.start && range.start <= para.byte_range.end {
                let local_s = range.start - para.byte_range.start;
                let local_e = range.end.min(para.byte_range.end) - para.byte_range.start;
                if let Some(ps) = para.wrapped.position_for_index(local_s, lh) {
                    let pe = para
                        .wrapped
                        .position_for_index(local_e, lh)
                        .unwrap_or(point(ps.x + px(4.0), ps.y));
                    let top = bounds.top() + para.y_offset + ps.y;
                    let right_x = if pe.y == ps.y {
                        pe.x.max(ps.x + px(1.0))
                    } else {
                        bounds.size.width
                    };
                    return Some(Bounds::from_corners(
                        point(bounds.left() + ps.x, top),
                        point(bounds.left() + right_x, top + lh),
                    ));
                }
            }
        }
        None
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.offset_to_utf16(self.index_for_mouse_position(point)))
    }
}

struct ImeTextElement {
    input: Entity<ImeInput>,
}

struct PrepaintState {
    paras: Vec<WrappedParaLayout>,
    line_height: Pixels,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
}

fn split_line_ranges(s: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch == '\n' {
            out.push(start..idx);
            start = idx + 1;
        }
    }
    out.push(start..s.len());
    out
}

fn shape_wrapped_paragraph(
    display_text: SharedString,
    font_size: Pixels,
    runs: &[TextRun],
    wrap_width: Option<Pixels>,
    window: &Window,
) -> WrappedLine {
    if let Ok(mut lines) =
        window
            .text_system()
            .shape_text(display_text, font_size, runs, wrap_width, None)
        && let Some(line) = lines.pop()
    {
        return line;
    }
    WrappedLine::default()
}

/// Computes visual row byte-ranges & x-anchors for a wrapped paragraph so selection quads
/// paint cleanly across every wrapped continuation row.
fn wrapped_visual_rows(wrapped: &WrappedLine) -> Vec<(Range<usize>, Pixels, Pixels)> {
    let mut rows = Vec::with_capacity(wrapped.wrap_boundaries().len() + 1);
    let mut row_start_byte = 0usize;
    let mut row_start_x = px(0.0);
    for wb in wrapped.wrap_boundaries() {
        if let Some(run) = wrapped.runs().get(wb.run_ix)
            && let Some(glyph) = run.glyphs.get(wb.glyph_ix)
        {
            rows.push((row_start_byte..glyph.index, row_start_x, glyph.position.x));
            row_start_byte = glyph.index;
            row_start_x = glyph.position.x;
        }
    }
    rows.push((
        row_start_byte..wrapped.len(),
        row_start_x,
        wrapped.unwrapped_layout.width,
    ));
    rows
}

impl Element for ImeTextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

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
        let (content, placeholder, _multiline, _read_only, wrap_enabled) = {
            let input = self.input.read(cx);
            (
                input.content.clone(),
                input.placeholder.clone(),
                input.multiline,
                input.read_only,
                input.wrap_enabled(),
            )
        };
        let style_snap = window.text_style();
        let font_size = style_snap.font_size.to_pixels(window.rem_size());
        let font = style_snap.font();
        let text_color = style_snap.color;
        let lh = window.line_height();

        let mut style = Style::default();
        style.size.width = relative(1.0).into();

        if !wrap_enabled {
            style.size.height = lh.into();
            return (window.request_layout(style, [], cx), ());
        }

        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, _cx| {
                let avail_w = known_dimensions.width.or(match available_space.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let width = avail_w.unwrap_or(px(360.0)).max(px(40.0));

                let mut total_rows = 0usize;
                if content.is_empty() {
                    if !placeholder.is_empty() {
                        let run = TextRun {
                            len: placeholder.len(),
                            font: font.clone(),
                            color: text_color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let w = shape_wrapped_paragraph(
                            placeholder.clone(),
                            font_size,
                            &[run],
                            Some(width),
                            window,
                        );
                        total_rows = w.wrap_boundaries().len() + 1;
                    } else {
                        total_rows = 1;
                    }
                } else {
                    for range in split_line_ranges(&content) {
                        if range.is_empty() {
                            total_rows += 1;
                            continue;
                        }
                        let para_text = SharedString::from(content[range].to_string());
                        let run = TextRun {
                            len: para_text.len(),
                            font: font.clone(),
                            color: text_color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let w = shape_wrapped_paragraph(
                            para_text,
                            font_size,
                            &[run],
                            Some(width),
                            window,
                        );
                        total_rows += w.wrap_boundaries().len() + 1;
                    }
                }

                // Measure full content height so the outer overflow_y_scroll container clips & scrolls
                // cleanly without long text ever overflowing past the composer box.
                // Start at exactly 1 line (20px inner -> 36px total with 14px padding + 2px border).
                let visible_lines = total_rows.max(1);
                size(width, lh * (visible_lines as f32))
            },
        );
        (layout_id, ())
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
        let content = input.content.clone();
        let placeholder = input.placeholder.clone();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let marked = input.marked_range.clone();
        let read_only = input.read_only;
        let code_lang = input.code_lang.clone();
        let wrap_width = input
            .wrap_enabled()
            .then(|| bounds.size.width.max(px(40.0)));
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let lh = window.line_height();

        let is_empty = content.is_empty();
        let ranges = if is_empty {
            vec![0..0]
        } else {
            split_line_ranges(&content)
        };

        let mut shaped_paras = Vec::with_capacity(ranges.len());
        let mut selections = Vec::new();
        let mut cursor_quad = None;
        let mut y_cursor = px(0.0);

        for range in ranges {
            let (display_text, text_color) = if is_empty {
                (placeholder.clone(), hsla(0.0, 0.0, 0.72, 0.48))
            } else {
                (SharedString::from(content[range.clone()].to_string()), style.color)
            };

            let base_run = TextRun {
                len: display_text.len(),
                font: style.font(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };

            let runs: Vec<TextRun> = if !is_empty
                && let Some(m) = marked.as_ref()
                && m.end > range.start
                && m.start < range.end
            {
                let ms = m.start.max(range.start) - range.start;
                let me = m.end.min(range.end) - range.start;
                vec![
                    TextRun {
                        len: ms,
                        ..base_run.clone()
                    },
                    TextRun {
                        len: me.saturating_sub(ms),
                        underline: Some(UnderlineStyle {
                            color: Some(rgb(0x38bdf8).into()),
                            thickness: px(1.5),
                            wavy: false,
                        }),
                        ..base_run.clone()
                    },
                    TextRun {
                        len: display_text.len().saturating_sub(me),
                        ..base_run
                    },
                ]
                .into_iter()
                .filter(|r| r.len > 0)
                .collect()
            } else if display_text.is_empty() {
                Vec::new()
            } else if let Some(ref lang) = code_lang {
                tokenize_code(lang, display_text.as_ref())
                    .into_iter()
                    .filter(|t| !t.text.is_empty())
                    .map(|t| TextRun {
                        len: t.text.len(),
                        color: rgb(t.kind.rgb()).into(),
                        ..base_run.clone()
                    })
                    .collect()
            } else {
                vec![base_run]
            };

            let wrapped = shape_wrapped_paragraph(
                display_text,
                font_size,
                &runs,
                wrap_width,
                window,
            );
            let visual_row_count = wrapped.wrap_boundaries().len() + 1;
            let para_height = lh * (visual_row_count as f32);

            if !selected_range.is_empty()
                && selected_range.end > range.start
                && selected_range.start <= range.end
            {
                let ls = selected_range.start.max(range.start) - range.start;
                let le = selected_range.end.min(range.end) - range.start;
                let rows = wrapped_visual_rows(&wrapped);
                let total_rows = rows.len();
                for (row_idx, (row_range, row_start_x, _row_end_x)) in rows.into_iter().enumerate() {
                    if le < row_range.start || ls > row_range.end {
                        continue;
                    }
                    let rs = ls.max(row_range.start);
                    let re = le.min(row_range.end);
                    if rs == re && !(selected_range.end > range.end && row_idx + 1 == total_rows) {
                        continue;
                    }
                    let x0 = (wrapped.unwrapped_layout.x_for_index(rs) - row_start_x).max(px(0.0));
                    let mut x1 =
                        (wrapped.unwrapped_layout.x_for_index(re) - row_start_x).max(px(0.0));
                    if (selected_range.end > range.end && row_idx + 1 == total_rows)
                        || (le > row_range.end)
                    {
                        x1 += px(6.0);
                    }
                    let y_top = bounds.top() + y_cursor + lh * (row_idx as f32);
                    if x1 > x0 {
                        selections.push(fill(
                            Bounds::from_corners(
                                point(bounds.left() + x0, y_top),
                                point(bounds.left() + x1, y_top + lh),
                            ),
                            rgba(0x38bdf848),
                        ));
                    }
                }
            } else if selected_range.is_empty()
                && !read_only
                && cursor >= range.start
                && cursor <= range.end
                && cursor_quad.is_none()
            {
                let local_cursor = cursor - range.start;
                let pos = wrapped
                    .position_for_index(local_cursor, lh)
                    .unwrap_or_else(|| point(px(0.0), px(0.0)));
                cursor_quad = Some(fill(
                    Bounds::new(
                        point(bounds.left() + pos.x, bounds.top() + y_cursor + pos.y),
                        size(px(1.5), lh),
                    ),
                    rgb(0x38bdf8),
                ));
            }

            shaped_paras.push(WrappedParaLayout {
                byte_range: range,
                y_offset: y_cursor,
                height: para_height,
                wrapped,
            });
            y_cursor += para_height;
        }

        PrepaintState {
            paras: shaped_paras,
            line_height: lh,
            cursor: cursor_quad,
            selections,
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
        let (focus_handle, read_only) = {
            let inp = self.input.read(cx);
            (inp.focus_handle.clone(), inp.read_only)
        };
        if !read_only {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        for sel in prepaint.selections.drain(..) {
            window.paint_quad(sel);
        }
        let lh = prepaint.line_height;
        for para in &prepaint.paras {
            let origin = point(bounds.left(), bounds.top() + para.y_offset);
            let _ = para.wrapped.paint(
                origin,
                lh,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        if !read_only
            && focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
        let paras_saved = std::mem::take(&mut prepaint.paras);
        let measured_visual_lines: usize = if paras_saved.is_empty() {
            1
        } else {
            paras_saved
                .iter()
                .map(|p| p.wrapped.wrap_boundaries().len() + 1)
                .sum::<usize>()
                .max(1)
        };
        self.input.update(cx, |input, cx| {
            let prev_multi = input.last_visual_lines > 1;
            input.last_paras = paras_saved;
            input.last_bounds = Some(bounds);
            input.last_line_height = lh;
            input.last_visual_lines = if input.content.is_empty() {
                1
            } else {
                measured_visual_lines
            };
            let next_multi = input.last_visual_lines > 1;
            if input.multiline && !input.read_only && prev_multi != next_multi {
                cx.emit(ImeInputEvent::VisualLinesChanged(input.last_visual_lines));
            }
            if input.multiline && !input.read_only && input.scroll_to_caret {
                input.scroll_to_caret = false;
                let cursor = input.cursor_offset();
                if let Some(pos) = input.visual_position_for_offset(cursor) {
                    let vp_h: f32 = input.scroll_handle.bounds().size.height.into();
                    let max_y: f32 = input.scroll_handle.max_offset().y.into();
                    if vp_h > 4.0 && max_y > 0.5 {
                        let cur_scroll: f32 = (-f32::from(input.scroll_handle.offset().y)).clamp(0.0, max_y);
                        let caret_top: f32 = pos.y.into();
                        let caret_bot: f32 = caret_top + f32::from(lh);
                        let mut next_scroll = cur_scroll;
                        if caret_top < cur_scroll {
                            next_scroll = caret_top;
                        } else if caret_bot > cur_scroll + vp_h {
                            next_scroll = (caret_bot - vp_h).min(max_y);
                        }
                        if (next_scroll - cur_scroll).abs() > 0.5 {
                            input
                                .scroll_handle
                                .set_offset(point(px(0.0), px(-next_scroll.clamp(0.0, max_y))));
                        }
                    }
                }
            }
        });
    }
}

impl Render for ImeInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let mut container = div()
            .flex()
            .w_full()
            .min_w_0()
            .key_context("WlInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::newline))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move));

        if self.read_only {
            if self.monospace {
                container = container
                    .font_family("monospace")
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(rgb(self.theme_code_bg_rgb))
                    .text_size(px(12.5))
                    .line_height(px(19.0))
                    .text_color(rgb(0xECEEF2));
            } else {
                container = container
                    .text_size(px(13.5))
                    .line_height(px(21.0))
                    .text_color(rgb(0xECEEF2));
            }
        } else {
            container = container
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .bg(rgb(self.theme_bg_rgb))
                .border_1()
                .border_color(if focused {
                    rgb(self.theme_focus_rgb)
                } else {
                    rgb(self.theme_border_rgb)
                })
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(rgb(0xECEEF2));
        }

        if self.multiline && !self.read_only {
            let max_y: f32 = self.scroll_handle.max_offset().y.into();
            let vp_h: f32 = self.scroll_handle.bounds().size.height.into();
            let off_y: f32 = self.scroll_handle.offset().y.into();
            let show_sb = max_y > 1.0 && vp_h > 10.0;
            let right_pad = self.right_inset_for_overlay + if show_sb { 10.0 } else { 0.0 };
            let mut scroll_inner = div()
                .id("ime-multiline-scroll")
                .track_scroll(&self.scroll_handle)
                .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                .w_full()
                .min_w_0()
                .overflow_y_scroll()
                .when(right_pad > 0.5, |el| el.pr(px(right_pad)))
                .child(ImeTextElement { input: cx.entity() });
            scroll_inner = if let Some(fixed_h) = self.multiline_fixed_h {
                scroll_inner.h(px(fixed_h))
            } else {
                scroll_inner
                    .min_h(px(20.0))
                    .max_h(px(self.multiline_max_h))
            };

            let mut scroll_wrap = div().relative().w_full().min_w_0().child(scroll_inner);
            if show_sb {
                let track_h = (vp_h - 4.0).max(12.0);
                let total_h = vp_h + max_y;
                let thumb_h = ((vp_h / total_h) * track_h).clamp(18.0, track_h);
                let frac = ((-off_y).clamp(0.0, max_y) / max_y).clamp(0.0, 1.0);
                let thumb_top = 2.0 + frac * (track_h - thumb_h);
                let sb_top = if self.right_inset_for_overlay > 0.5 { 26.0 } else { 2.0 };
                let sb_track_h = (vp_h - sb_top - 2.0).max(12.0);
                let sb_thumb_h = ((vp_h / total_h) * sb_track_h).clamp(16.0, sb_track_h);
                let sb_thumb_top = frac * (sb_track_h - sb_thumb_h);
                let _ = (track_h, thumb_h, thumb_top);
                scroll_wrap = scroll_wrap.child(
                    div()
                        .absolute()
                        .top(px(sb_top))
                        .right(px(1.0))
                        .bottom(px(2.0))
                        .w(px(5.0))
                        .rounded(px(3.0))
                        .bg(rgba(0x1e293b99))
                        .child(
                            div()
                                .absolute()
                                .top(px(sb_thumb_top))
                                .left_0()
                                .right_0()
                                .h(px(sb_thumb_h))
                                .rounded(px(3.0))
                                .bg(rgba(0x64748bcc)),
                        ),
                );
            }
            return container.overflow_hidden().child(scroll_wrap);
        }

        container.child(ImeTextElement { input: cx.entity() })
    }
}

impl Focusable for ImeInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
