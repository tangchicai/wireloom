//! Custom GPUI `Element` overlay scrollbar adapted from `gpui-component`'s
//! `Scrollbar` / `ScrollbarState` / `ScrollableHandle` architecture for `gpui = "0.3.0"`.
//!
//! Design invariants:
//! - Live geometry: reads `ScrollableHandle` bounds, max offset, and offset directly
//!   during `prepaint` and `paint` (after the sibling scrollable container finishes
//!   layout/prepaint), eliminating 1-frame lag, async-image desync, and resize jumps.
//! - Window-level drag capture: uses `window.capture_pointer(hitbox.id)` plus
//!   `window.on_mouse_event` capture-phase `MouseMoveEvent` / `MouseUpEvent` so
//!   dragging never drops when the cursor drifts horizontally off-track or leaves
//!   the window edge.
//! - Fitts's Law: flush against `right: 0` (vertical) / `bottom: 0` (horizontal)
//!   with a 12px hit target so slamming the cursor to `x = screen_width - 1` when
//!   maximized directly grabs the scrollbar.
//! - Zero-idle CPU: strictly event-driven (no background timers or fade animations).
//! - Pure Neutral Obsidian theming: driven 100% by `ThemeTokens`.

use std::cell::Cell;
use std::panic::Location;
use std::rc::Rc;

use gpui::{
    App, BorderStyle, Bounds, Corners, CursorStyle, DispatchPhase, Edges, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, Length, ListState,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Position,
    ScrollHandle, Size, Style, UniformListScrollHandle, Window, fill, point, px, quad, rgb, rgba,
    size, transparent_black,
};
use wireloom_ui_common::ThemeTokens;

/// Hitbox thickness along the cross axis (flush to container edge for Fitts's Law).
const BAR_HITBOX_THICKNESS: f32 = 12.0;
/// Resting visual thumb width (sleek neutral pill, no track background).
const THUMB_IDLE_THICKNESS: f32 = 6.0;
/// Resting inset from the container outer edge.
const THUMB_IDLE_EDGE_INSET: f32 = 2.0;
/// Expanded visual thumb width while hovered or dragged.
const THUMB_ACTIVE_THICKNESS: f32 = 8.0;
/// Active inset from the container outer edge.
const THUMB_ACTIVE_EDGE_INSET: f32 = 1.0;
/// Padding at both ends of the scroll track.
const TRACK_END_PAD: f32 = 2.0;
/// Minimum visual thumb length along the scroll axis.
const MIN_THUMB_LEN: f32 = 28.0;

/// Unified scroll handle interface compatible with `ScrollHandle`,
/// `UniformListScrollHandle`, and `ListState` (matching `gpui-component`).
pub trait ScrollableHandle: Clone + 'static {
    fn viewport(&self) -> Bounds<Pixels>;
    fn max_offset(&self) -> Point<Pixels>;
    fn offset(&self) -> Point<Pixels>;
    fn set_offset(&self, offset: Point<Pixels>);

    #[allow(dead_code)]
    fn content_size(&self) -> Size<Pixels> {
        let vp = self.viewport().size;
        let max = self.max_offset();
        size(vp.width + max.x, vp.height + max.y)
    }

    fn drag_started(&self) {}
    fn drag_ended(&self) {}
}

impl ScrollableHandle for ScrollHandle {
    fn viewport(&self) -> Bounds<Pixels> {
        self.bounds()
    }

    fn max_offset(&self) -> Point<Pixels> {
        ScrollHandle::max_offset(self)
    }

    fn offset(&self) -> Point<Pixels> {
        ScrollHandle::offset(self)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        ScrollHandle::set_offset(self, offset);
    }
}

impl ScrollableHandle for UniformListScrollHandle {
    fn viewport(&self) -> Bounds<Pixels> {
        self.0.borrow().base_handle.bounds()
    }

    fn max_offset(&self) -> Point<Pixels> {
        self.0.borrow().base_handle.max_offset()
    }

    fn offset(&self) -> Point<Pixels> {
        self.0.borrow().base_handle.offset()
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.0.borrow().base_handle.set_offset(offset);
    }
}

impl ScrollableHandle for ListState {
    fn viewport(&self) -> Bounds<Pixels> {
        self.viewport_bounds()
    }

    fn max_offset(&self) -> Point<Pixels> {
        self.max_offset_for_scrollbar()
    }

    fn offset(&self) -> Point<Pixels> {
        self.scroll_px_offset_for_scrollbar()
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.set_offset_from_scrollbar(offset);
    }

    fn drag_started(&self) {
        self.scrollbar_drag_started();
    }

    fn drag_ended(&self) {
        self.scrollbar_drag_ended();
    }
}

/// Scrollbar orientation axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ScrollbarAxis {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Default)]
struct ScrollbarStateInner {
    hovered: bool,
    dragging: bool,
    drag_grab_offset: f32,
}

/// Persistent lightweight interaction state for a [`Scrollbar`].
/// Store one instance per scrollable region on the owning view.
#[derive(Clone, Debug, Default)]
pub struct ScrollbarState(Rc<Cell<ScrollbarStateInner>>);

impl ScrollbarState {
    pub fn new() -> Self {
        Self(Rc::new(Cell::new(ScrollbarStateInner::default())))
    }

    pub fn is_hovered(&self) -> bool {
        self.0.get().hovered
    }

    pub fn is_dragging(&self) -> bool {
        self.0.get().dragging
    }

    fn set_hovered(&self, hovered: bool) {
        let mut s = self.0.get();
        s.hovered = hovered;
        self.0.set(s);
    }

    fn start_drag(&self, grab_offset: f32) {
        let mut s = self.0.get();
        s.dragging = true;
        s.hovered = true;
        s.drag_grab_offset = grab_offset;
        self.0.set(s);
    }

    fn drag_grab_offset(&self) -> f32 {
        self.0.get().drag_grab_offset
    }

    fn end_drag(&self, still_hovered: bool) {
        let mut s = self.0.get();
        s.dragging = false;
        s.hovered = still_hovered;
        self.0.set(s);
    }

    fn clear_all(&self) {
        self.0.set(ScrollbarStateInner::default());
    }
}

/// Scrollbar colors derived strictly from shared `ThemeTokens` (zero hardcoded Slate blue).
#[derive(Clone, Copy, Debug)]
pub struct ScrollbarColors {
    pub track_hover_bg: Hsla,
    pub track_drag_bg: Hsla,
    pub thumb_idle_bg: Hsla,
    pub thumb_hover_bg: Hsla,
    pub thumb_drag_bg: Hsla,
}

impl ScrollbarColors {
    pub fn from_theme(theme: ThemeTokens) -> Self {
        let accent: Hsla = rgb(theme.accent_rgb).into();
        let muted: Hsla = rgb(theme.text_muted_rgb).into();
        // Pure neutral idle pill using theme's neutral muted gray with soft alpha
        let thumb_idle_bg = Hsla {
            a: 0.45,
            ..muted
        };
        let thumb_hover_bg = Hsla {
            a: 0.85,
            ..accent
        };
        let thumb_drag_bg = Hsla {
            a: 1.0,
            ..accent
        };
        Self {
            track_hover_bg: rgba(0xffffff0c).into(),
            track_drag_bg: rgba(0xffffff14).into(),
            thumb_idle_bg,
            thumb_hover_bg,
            thumb_drag_bg,
        }
    }
}

type ScrollChangeCallback = Rc<dyn Fn(Point<Pixels>, Point<Pixels>, &mut Window, &mut App)>;
type DragEndCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Computed single-axis scrollbar metrics for the current paint frame.
#[derive(Clone, Copy, Debug)]
struct AxisMetrics {
    track_start: f32,
    track_len: f32,
    max_scroll: f32,
    cur_scroll: f32,
    thumb_len: f32,
    thumb_pos: f32,
    travel: f32,
}

impl AxisMetrics {
    fn compute<H: ScrollableHandle>(
        handle: &H,
        bar_bounds: Bounds<Pixels>,
        axis: ScrollbarAxis,
    ) -> Option<Self> {
        let max_off = handle.max_offset();
        let cur_off = handle.offset();
        let vp_bounds = handle.viewport();

        let (max_scroll, cur_raw, vp_len, raw_start, raw_len) = match axis {
            ScrollbarAxis::Vertical => {
                let max_y: f32 = max_off.y.into();
                let off_y: f32 = cur_off.y.into();
                let vp_h: f32 = vp_bounds.size.height.into();
                let origin_y: f32 = bar_bounds.origin.y.into();
                let bar_h: f32 = bar_bounds.size.height.into();
                (max_y, -off_y, vp_h, origin_y, bar_h)
            }
            ScrollbarAxis::Horizontal => {
                let max_x: f32 = max_off.x.into();
                let off_x: f32 = cur_off.x.into();
                let vp_w: f32 = vp_bounds.size.width.into();
                let origin_x: f32 = bar_bounds.origin.x.into();
                let bar_w: f32 = bar_bounds.size.width.into();
                (max_x, -off_x, vp_w, origin_x, bar_w)
            }
        };

        let track_len = raw_len - TRACK_END_PAD * 2.0;
        if max_scroll <= 1.0 || track_len <= 20.0 {
            return None;
        }
        let effective_vp = if vp_len > 1.0 { vp_len } else { raw_len };
        let total_content = effective_vp + max_scroll;
        let thumb_len = ((effective_vp / total_content) * track_len)
            .clamp(MIN_THUMB_LEN.min(track_len), track_len);
        let travel = (track_len - thumb_len).max(1.0);
        let cur_scroll = cur_raw.clamp(0.0, max_scroll);
        let frac = (cur_scroll / max_scroll).clamp(0.0, 1.0);
        let thumb_pos = frac * travel;

        Some(Self {
            track_start: raw_start + TRACK_END_PAD,
            track_len,
            max_scroll,
            cur_scroll,
            thumb_len,
            thumb_pos,
            travel,
        })
    }
}

/// Overlay custom `Element` scrollbar bound to any [`ScrollableHandle`].
///
/// Place this element as a sibling **after** the scrollable container inside a
/// `.relative()` wrapper so `prepaint` and `paint` always observe up-to-date
/// viewport bounds and content scroll limits on the exact same frame.
pub struct Scrollbar<H: ScrollableHandle> {
    id: ElementId,
    axis: ScrollbarAxis,
    state: ScrollbarState,
    handle: H,
    colors: ScrollbarColors,
    on_scroll_change: Option<ScrollChangeCallback>,
    on_drag_end: Option<DragEndCallback>,
}

impl<H: ScrollableHandle> Scrollbar<H> {
    /// Create a vertical overlay scrollbar flush to `right: 0`.
    pub fn vertical(
        id: impl Into<ElementId>,
        state: &ScrollbarState,
        handle: &H,
        theme: ThemeTokens,
    ) -> Self {
        Self {
            id: id.into(),
            axis: ScrollbarAxis::Vertical,
            state: state.clone(),
            handle: handle.clone(),
            colors: ScrollbarColors::from_theme(theme),
            on_scroll_change: None,
            on_drag_end: None,
        }
    }

    /// Create a horizontal overlay scrollbar flush to `bottom: 0`.
    #[allow(dead_code)]
    pub fn horizontal(
        id: impl Into<ElementId>,
        state: &ScrollbarState,
        handle: &H,
        theme: ThemeTokens,
    ) -> Self {
        Self {
            id: id.into(),
            axis: ScrollbarAxis::Horizontal,
            state: state.clone(),
            handle: handle.clone(),
            colors: ScrollbarColors::from_theme(theme),
            on_scroll_change: None,
            on_drag_end: None,
        }
    }

    /// Optional callback invoked when user clicks track or drags thumb.
    /// Receives `(new_offset, max_offset, window, cx)`.
    pub fn on_scroll_change(
        mut self,
        cb: impl Fn(Point<Pixels>, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_scroll_change = Some(Rc::new(cb));
        self
    }

    /// Optional callback invoked once when a scrollbar thumb drag ends.
    pub fn on_drag_end(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_drag_end = Some(Rc::new(cb));
        self
    }
}

pub struct ScrollbarPrepaintState {
    hitbox: Option<Hitbox>,
}

fn apply_axis_scroll<H: ScrollableHandle>(
    axis: ScrollbarAxis,
    handle: &H,
    new_scroll: f32,
    max_scroll: f32,
    on_change: &Option<ScrollChangeCallback>,
    window: &mut Window,
    cx: &mut App,
) {
    let clamped = new_scroll.clamp(0.0, max_scroll.max(0.0));
    let cur = handle.offset();
    let new_off = match axis {
        ScrollbarAxis::Vertical => point(cur.x, px(-clamped)),
        ScrollbarAxis::Horizontal => point(px(-clamped), cur.y),
    };
    handle.set_offset(new_off);
    if let Some(cb) = on_change {
        cb(new_off, handle.max_offset(), window, cx);
    }
}

impl<H: ScrollableHandle> Element for Scrollbar<H> {
    type RequestLayoutState = ();
    type PrepaintState = ScrollbarPrepaintState;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        match self.axis {
            ScrollbarAxis::Vertical => {
                style.inset = Edges {
                    top: px(0.0).into(),
                    right: px(0.0).into(),
                    bottom: px(0.0).into(),
                    left: Length::Auto,
                };
                style.size.width = px(BAR_HITBOX_THICKNESS).into();
                style.size.height = Length::Auto;
            }
            ScrollbarAxis::Horizontal => {
                style.inset = Edges {
                    top: Length::Auto,
                    right: px(0.0).into(),
                    bottom: px(0.0).into(),
                    left: px(0.0).into(),
                };
                style.size.width = Length::Auto;
                style.size.height = px(BAR_HITBOX_THICKNESS).into();
            }
        }
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        if AxisMetrics::compute(&self.handle, bounds, self.axis).is_none() {
            // Content fits inside viewport — no scrollbar & no lingering drag/hover state.
            if self.state.is_dragging() || self.state.is_hovered() {
                self.state.clear_all();
            }
            return ScrollbarPrepaintState { hitbox: None };
        }
        // Block clicks/hovers behind the 12px scrollbar zone, while preserving wheel scroll!
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
        ScrollbarPrepaintState {
            hitbox: Some(hitbox),
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let Some(hitbox) = prepaint.hitbox.clone() else {
            return;
        };
        let Some(metrics) = AxisMetrics::compute(&self.handle, bounds, self.axis) else {
            return;
        };

        let is_dragging = self.state.is_dragging();
        let is_hovered = is_dragging || hitbox.is_hovered(window);
        if self.state.is_hovered() != is_hovered {
            self.state.set_hovered(is_hovered);
        }

        // Cursor feedback (keep closed-hand cursor across the whole window while dragging).
        if is_dragging {
            window.set_window_cursor_style(CursorStyle::ClosedHand);
        } else {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
        }

        // 1. Track background: invisible at rest, subtly illuminated on hover/drag.
        if is_dragging || is_hovered {
            let track_bg = if is_dragging {
                self.colors.track_drag_bg
            } else {
                self.colors.track_hover_bg
            };
            window.paint_quad(fill(bounds, track_bg));
        }

        // 2. Thumb pill: 6px neutral at rest, expands to 8px theme-accented on hover/drag.
        let (thumb_thickness, edge_inset, thumb_bg) = if is_dragging {
            (
                THUMB_ACTIVE_THICKNESS,
                THUMB_ACTIVE_EDGE_INSET,
                self.colors.thumb_drag_bg,
            )
        } else if is_hovered {
            (
                THUMB_ACTIVE_THICKNESS,
                THUMB_ACTIVE_EDGE_INSET,
                self.colors.thumb_hover_bg,
            )
        } else {
            (
                THUMB_IDLE_THICKNESS,
                THUMB_IDLE_EDGE_INSET,
                self.colors.thumb_idle_bg,
            )
        };

        let thumb_bounds = match self.axis {
            ScrollbarAxis::Vertical => {
                let x = bounds.right() - px(edge_inset + thumb_thickness);
                let y = px(metrics.track_start + metrics.thumb_pos);
                Bounds::new(point(x, y), size(px(thumb_thickness), px(metrics.thumb_len)))
            }
            ScrollbarAxis::Horizontal => {
                let x = px(metrics.track_start + metrics.thumb_pos);
                let y = bounds.bottom() - px(edge_inset + thumb_thickness);
                Bounds::new(point(x, y), size(px(metrics.thumb_len), px(thumb_thickness)))
            }
        };

        let radius = px(thumb_thickness * 0.5);
        window.paint_quad(quad(
            thumb_bounds,
            Corners::all(radius),
            thumb_bg,
            Edges::all(px(0.0)),
            transparent_black(),
            BorderStyle::Solid,
        ));

        // 3. Window-level mouse event handlers (no-drop drag + live geometry + track click).
        let axis = self.axis;

        // 3a. MouseDown on thumb or empty track
        {
            let state = self.state.clone();
            let handle = self.handle.clone();
            let hitbox = hitbox.clone();
            let on_change = self.on_scroll_change.clone();
            window.on_mouse_event(
                move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || ev.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    let Some(m) = AxisMetrics::compute(&handle, bounds, axis) else {
                        return;
                    };
                    let click_coord: f32 = match axis {
                        ScrollbarAxis::Vertical => ev.position.y.into(),
                        ScrollbarAxis::Horizontal => ev.position.x.into(),
                    };
                    let rel = (click_coord - m.track_start).clamp(0.0, m.track_len);
                    let grab_offset = if rel >= m.thumb_pos && rel <= m.thumb_pos + m.thumb_len {
                        // Grabbed thumb directly: preserve exact grab point with zero jump.
                        rel - m.thumb_pos
                    } else {
                        // Clicked empty track: jump thumb center to pointer & begin dragging.
                        let new_pos = (rel - m.thumb_len * 0.5).clamp(0.0, m.travel);
                        let new_scroll = (new_pos / m.travel) * m.max_scroll;
                        apply_axis_scroll(
                            axis,
                            &handle,
                            new_scroll,
                            m.max_scroll,
                            &on_change,
                            window,
                            cx,
                        );
                        m.thumb_len * 0.5
                    };
                    handle.drag_started();
                    state.start_drag(grab_offset);
                    window.capture_pointer(hitbox.id);
                    window.refresh();
                },
            );
        }

        // 3b. Window-level MouseMove: capture-phase no-drop drag + bubble-phase hover sync
        {
            let state = self.state.clone();
            let handle = self.handle.clone();
            let hitbox = hitbox.clone();
            let on_change = self.on_scroll_change.clone();
            let on_drag_end = self.on_drag_end.clone();
            window.on_mouse_event(
                move |ev: &MouseMoveEvent, phase, window, cx| {
                    if state.is_dragging() {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        // Safety recovery if button was released outside the window without MouseUp.
                        if ev.pressed_button != Some(MouseButton::Left) {
                            state.end_drag(hitbox.is_hovered(window));
                            handle.drag_ended();
                            window.release_pointer();
                            if let Some(cb) = &on_drag_end {
                                cb(window, cx);
                            }
                            window.refresh();
                            return;
                        }
                        cx.stop_propagation();
                        let Some(m) = AxisMetrics::compute(&handle, bounds, axis) else {
                            return;
                        };
                        let cur_coord: f32 = match axis {
                            ScrollbarAxis::Vertical => ev.position.y.into(),
                            ScrollbarAxis::Horizontal => ev.position.x.into(),
                        };
                        let grab = state.drag_grab_offset();
                        let new_pos = (cur_coord - m.track_start - grab).clamp(0.0, m.travel);
                        let frac = (new_pos / m.travel).clamp(0.0, 1.0);
                        let target_scroll = frac * m.max_scroll;
                        let at_edge = (target_scroll <= 0.0 && m.cur_scroll > 0.0)
                            || (target_scroll >= m.max_scroll && m.cur_scroll < m.max_scroll);
                        if at_edge || (target_scroll - m.cur_scroll).abs() > 0.05 {
                            apply_axis_scroll(
                                axis,
                                &handle,
                                target_scroll,
                                m.max_scroll,
                                &on_change,
                                window,
                                cx,
                            );
                        }
                        window.refresh();
                    } else if phase == DispatchPhase::Bubble {
                        let now_hovered = hitbox.is_hovered(window);
                        if now_hovered != state.is_hovered() {
                            state.set_hovered(now_hovered);
                            window.refresh();
                        }
                    }
                },
            );
        }

        // 3c. Window-level MouseUp: capture-phase guaranteed drag termination
        {
            let state = self.state.clone();
            let handle = self.handle.clone();
            let hitbox = hitbox.clone();
            let on_drag_end = self.on_drag_end.clone();
            window.on_mouse_event(
                move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture
                        || ev.button != MouseButton::Left
                        || !state.is_dragging()
                    {
                        return;
                    }
                    cx.stop_propagation();
                    state.end_drag(hitbox.is_hovered(window));
                    handle.drag_ended();
                    window.release_pointer();
                    if let Some(cb) = &on_drag_end {
                        cb(window, cx);
                    }
                    window.refresh();
                },
            );
        }
    }
}
