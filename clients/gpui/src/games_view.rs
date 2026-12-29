//! Pure-Rust GPUI vector board & Win-Rate Sparkline renderers for Yijie Xiangqi (9x10)
//! and Gomoku (15x15). Renders strictly from `ipc::GameStateSnapshot` (zero rules/AI here).

use gpui::{
    Bounds, PathBuilder, Pixels, Point, Window, canvas, div, fill, point, prelude::*, px, rgb,
    rgba, size,
};
use wireloom_proto::ipc::v1 as ipc;
use wireloom_ui_common::games_ui::{
    GM_BOARD_BG_RGB, GM_FORBIDDEN_RGB, GM_GRID_LINE_RGB, GM_STAR_DOT_RGB, GM_STAR_POINTS,
    GM_WIN_LINE_RGB, XQ_BLACK_INK_RGB, XQ_BOARD_BG_RGB, XQ_BOARD_FRAME_RGB, XQ_GRID_LINE_RGB,
    XQ_HINT_ARROW_RGB, XQ_LAST_MOVE_RGB, XQ_PIECE_FILL_RGB, XQ_PIECE_HIDDEN_BLACK_RGB,
    XQ_PIECE_HIDDEN_RED_RGB, XQ_RED_INK_RGB, XQ_SELECT_RING_RGB, gm_cell_to_vis, gm_vis_to_cell,
    xq_piece_char, xq_slot_corner_char, xq_sq_to_vis, xq_vis_to_sq,
};

fn stroke_line(window: &mut Window, p0: Point<Pixels>, p1: Point<Pixels>, width: f32, color: gpui::Hsla) {
    let mut pb = PathBuilder::stroke(px(width));
    pb.move_to(p0);
    pb.line_to(p1);
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn fill_circle(window: &mut Window, cx: f32, cy: f32, r: f32, color: gpui::Hsla) {
    let mut pb = PathBuilder::fill();
    let segs = 24;
    for i in 0..segs {
        let ang = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let pt = point(px(cx + ang.cos() * r), px(cy + ang.sin() * r));
        if i == 0 {
            pb.move_to(pt);
        } else {
            pb.line_to(pt);
        }
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn stroke_circle(window: &mut Window, cx: f32, cy: f32, r: f32, width: f32, color: gpui::Hsla) {
    let mut pb = PathBuilder::stroke(px(width));
    let segs = 24;
    for i in 0..=segs {
        let ang = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let pt = point(px(cx + ang.cos() * r), px(cy + ang.sin() * r));
        if i == 0 {
            pb.move_to(pt);
        } else {
            pb.line_to(pt);
        }
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// Computes Xiangqi board geometry `(ox, oy, cell)` inside container `bounds`.
pub fn xq_board_geom(bounds: Bounds<Pixels>) -> (f32, f32, f32) {
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    let cell = (w / 9.4).min(h / 10.4).max(16.0);
    let bw = cell * 8.0;
    let bh = cell * 9.0;
    let ox = f32::from(bounds.origin.x) + (w - bw) * 0.5;
    let oy = f32::from(bounds.origin.y) + (h - bh) * 0.5;
    (ox, oy, cell)
}

/// Computes Gomoku board geometry `(gx0, gy0, cell, ox, oy, side)` inside container `bounds`.
pub fn gm_board_geom(bounds: Bounds<Pixels>) -> (f32, f32, f32, f32, f32, f32) {
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    let side = w.min(h).max(80.0);
    let ox = f32::from(bounds.origin.x) + (w - side) * 0.5;
    let oy = f32::from(bounds.origin.y) + (h - side) * 0.5;
    let pad = side * 0.055;
    let cell = (side - pad * 2.0) / 14.0;
    (ox + pad, oy + pad, cell, ox, oy, side)
}

pub fn hit_test_board(
    st: &ipc::GameStateSnapshot,
    bounds: Bounds<Pixels>,
    click: Point<Pixels>,
) -> Option<i32> {
    let x: f32 = click.x.into();
    let y: f32 = click.y.into();
    if st.active_game == "gomoku" {
        let (gx0, gy0, cell, _, _, _) = gm_board_geom(bounds);
        let col = ((x - gx0) / cell).round() as i32;
        let row = ((y - gy0) / cell).round() as i32;
        if (0..15).contains(&col) && (0..15).contains(&row) {
            return Some(gm_vis_to_cell(col as usize, row as usize, st.flipped) as i32);
        }
    } else {
        let (ox, oy, cell) = xq_board_geom(bounds);
        let col = ((x - ox) / cell).round() as i32;
        let row = ((y - oy) / cell).round() as i32;
        if (0..9).contains(&col) && (0..10).contains(&row) {
            return Some(xq_vis_to_sq(col as usize, row as usize, st.flipped) as i32);
        }
    }
    None
}

/// Renders the vector board canvas + crisp GPUI text labels (pieces, river, corner slot badges).
pub fn render_board_view(
    st: ipc::GameStateSnapshot,
    selected_sq: Option<i32>,
    accent_rgb: u32,
    bounds_sink: std::sync::Arc<std::sync::Mutex<Bounds<Pixels>>>,
) -> gpui::Div {
    let is_gomoku = st.active_game == "gomoku";
    let st_paint = st.clone();
    let sink_paint = bounds_sink.clone();

    let bg_canvas = canvas(
        move |bounds, _, _| {
            if let Ok(mut b) = sink_paint.lock() {
                *b = bounds;
            }
            bounds
        },
        move |bounds, _, window, _| {
            if is_gomoku {
                paint_gomoku(window, bounds, &st_paint, accent_rgb);
            } else {
                paint_xiangqi(window, bounds, &st_paint, selected_sq, accent_rgb);
            }
        },
    )
    .size_full();

    // Overlay crisp GPUI piece glyphs for Xiangqi (hardware text subpixel AA!)
    let mut overlay = div().relative().size_full().child(bg_canvas);
    if !is_gomoku
        && let Ok(bounds) = bounds_sink.lock().map(|b| *b)
        && f32::from(bounds.size.width) > 40.0
    {
        let (ox, oy, cell) = xq_board_geom(bounds);
        let local_ox = ox - f32::from(bounds.origin.x);
        let local_oy = oy - f32::from(bounds.origin.y);
        let pr = cell * 0.42;
        let font_sz = (cell * 0.44).clamp(11.0, 26.0);
        let corner_sz = (cell * 0.20).clamp(8.0, 11.5);

        // River labels
        let (l_txt, r_txt) = if st.flipped { ("汉  界", "楚  河") } else { ("楚  河", "汉  界") };
        let ry = local_oy + 4.5 * cell - font_sz * 0.5;
        overlay = overlay
            .child(
                div()
                    .absolute()
                    .left(px(local_ox + 1.0 * cell))
                    .top(px(ry))
                    .w(px(cell * 2.0))
                    .flex()
                    .justify_center()
                    .text_size(px((cell * 0.36).clamp(11.0, 20.0)))
                    .text_color(rgb(0x6E5333))
                    .child(l_txt),
            )
            .child(
                div()
                    .absolute()
                    .left(px(local_ox + 5.0 * cell))
                    .top(px(ry))
                    .w(px(cell * 2.0))
                    .flex()
                    .justify_center()
                    .text_size(px((cell * 0.36).clamp(11.0, 20.0)))
                    .text_color(rgb(0x6E5333))
                    .child(r_txt),
            );

        for (sq, &pc) in st.xiangqi_board.iter().take(90).enumerate() {
            if pc == 0 {
                continue;
            }
            let (vc, vr) = xq_sq_to_vis(sq, st.flipped);
            let cx = local_ox + vc as f32 * cell;
            let cy = local_oy + vr as f32 * cell;
            let is_red = pc > 0;
            let is_hidden = pc.abs() < 10;
            let ink = if is_hidden {
                0xF5EBD6
            } else if is_red {
                XQ_RED_INK_RGB
            } else {
                XQ_BLACK_INK_RGB
            };
            let mut piece_box = div()
                .absolute()
                .left(px(cx - pr))
                .top(px(cy - pr))
                .w(px(pr * 2.0))
                .h(px(pr * 2.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(font_sz))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(ink))
                .child(xq_piece_char(pc));

            if is_hidden {
                let badge = xq_slot_corner_char(sq, is_red);
                if !badge.is_empty() {
                    piece_box = piece_box.child(
                        div()
                            .absolute()
                            .top(px(1.0))
                            .right(px(2.0))
                            .text_size(px(corner_sz))
                            .text_color(rgb(0xFDE68A))
                            .child(badge),
                    );
                }
            }
            overlay = overlay.child(piece_box);
        }
    }

    overlay
}

fn paint_xiangqi(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    st: &ipc::GameStateSnapshot,
    selected_sq: Option<i32>,
    accent_rgb: u32,
) {
    let (ox, oy, cell) = xq_board_geom(bounds);
    let bw = cell * 8.0;
    let bh = cell * 9.0;
    let margin = cell * 0.58;

    window.paint_quad(fill(
        Bounds::new(
            point(px(ox - margin - 4.0), px(oy - margin - 4.0)),
            size(px(bw + (margin + 4.0) * 2.0), px(bh + (margin + 4.0) * 2.0)),
        ),
        rgb(XQ_BOARD_FRAME_RGB),
    ));
    window.paint_quad(fill(
        Bounds::new(
            point(px(ox - margin), px(oy - margin)),
            size(px(bw + margin * 2.0), px(bh + margin * 2.0)),
        ),
        rgb(XQ_BOARD_BG_RGB),
    ));

    let line_col: gpui::Hsla = rgb(XQ_GRID_LINE_RGB).into();
    for r in 0..10 {
        let y = oy + r as f32 * cell;
        stroke_line(window, point(px(ox), px(y)), point(px(ox + bw), px(y)), 1.2, line_col);
    }
    for c in 0..9 {
        let x = ox + c as f32 * cell;
        if c == 0 || c == 8 {
            stroke_line(window, point(px(x), px(oy)), point(px(x), px(oy + bh)), 1.6, line_col);
        } else {
            stroke_line(window, point(px(x), px(oy)), point(px(x), px(oy + 4.0 * cell)), 1.2, line_col);
            stroke_line(window, point(px(x), px(oy + 5.0 * cell)), point(px(x), px(oy + bh)), 1.2, line_col);
        }
    }
    for &(r0, r1) in &[(0.0f32, 2.0f32), (7.0f32, 9.0f32)] {
        stroke_line(
            window,
            point(px(ox + 3.0 * cell), px(oy + r0 * cell)),
            point(px(ox + 5.0 * cell), px(oy + r1 * cell)),
            1.2,
            line_col,
        );
        stroke_line(
            window,
            point(px(ox + 5.0 * cell), px(oy + r0 * cell)),
            point(px(ox + 3.0 * cell), px(oy + r1 * cell)),
            1.2,
            line_col,
        );
    }

    if let Some(last) = st.xiangqi_moves.last() {
        let col: gpui::Hsla = rgb(XQ_LAST_MOVE_RGB).into();
        for sq in [last.from_sq, last.to_sq] {
            if (0..90).contains(&sq) {
                let (vc, vr) = xq_sq_to_vis(sq as usize, st.flipped);
                stroke_circle(window, ox + vc as f32 * cell, oy + vr as f32 * cell, cell * 0.46, 2.4, col);
            }
        }
    }

    if let Some(sel) = selected_sq
        && (0..90).contains(&sel)
    {
        let (vc, vr) = xq_sq_to_vis(sel as usize, st.flipped);
        stroke_circle(
            window,
            ox + vc as f32 * cell,
            oy + vr as f32 * cell,
            cell * 0.47,
            2.8,
            rgb(XQ_SELECT_RING_RGB).into(),
        );
    }

    let pr = cell * 0.42;
    for (sq, &pc) in st.xiangqi_board.iter().take(90).enumerate() {
        if pc == 0 {
            continue;
        }
        let (vc, vr) = xq_sq_to_vis(sq, st.flipped);
        let cx = ox + vc as f32 * cell;
        let cy = oy + vr as f32 * cell;
        let is_red = pc > 0;
        let is_hidden = pc.abs() < 10;

        fill_circle(window, cx + 1.2, cy + 1.8, pr, rgba(0x0000004c).into());
        let bg = if is_hidden {
            if is_red { XQ_PIECE_HIDDEN_RED_RGB } else { XQ_PIECE_HIDDEN_BLACK_RGB }
        } else {
            XQ_PIECE_FILL_RGB
        };
        let ink = if is_hidden {
            0xF5EBD6
        } else if is_red {
            XQ_RED_INK_RGB
        } else {
            XQ_BLACK_INK_RGB
        };
        fill_circle(window, cx, cy, pr, rgb(bg).into());
        stroke_circle(window, cx, cy, pr, 1.8, rgb(ink).into());
        stroke_circle(window, cx, cy, pr * 0.84, 1.0, rgb(ink).into());
    }

    if st.assist_allowed
        && let Some(best) = st.candidates.first()
        && (0..90).contains(&best.from_sq)
        && (0..90).contains(&best.to_sq)
    {
        let (fc, fr) = xq_sq_to_vis(best.from_sq as usize, st.flipped);
        let (tc, tr) = xq_sq_to_vis(best.to_sq as usize, st.flipped);
        let x0 = ox + fc as f32 * cell;
        let y0 = oy + fr as f32 * cell;
        let x1 = ox + tc as f32 * cell;
        let y1 = oy + tr as f32 * cell;
        let col: gpui::Hsla = rgb(if accent_rgb != 0 { accent_rgb } else { XQ_HINT_ARROW_RGB }).into();
        stroke_line(window, point(px(x0), px(y0)), point(px(x1), px(y1)), (cell * 0.09).clamp(3.0, 5.5), col);
        fill_circle(window, x1, y1, (cell * 0.14).clamp(4.0, 7.0), col);
    }
}

fn paint_gomoku(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    st: &ipc::GameStateSnapshot,
    accent_rgb: u32,
) {
    let (gx0, gy0, cell, ox, oy, side) = gm_board_geom(bounds);
    let span = cell * 14.0;

    window.paint_quad(fill(
        Bounds::new(point(px(ox), px(oy)), size(px(side), px(side))),
        rgb(GM_BOARD_BG_RGB),
    ));

    let line_col: gpui::Hsla = rgb(GM_GRID_LINE_RGB).into();
    for i in 0..15 {
        let d = i as f32 * cell;
        stroke_line(window, point(px(gx0), px(gy0 + d)), point(px(gx0 + span), px(gy0 + d)), 1.1, line_col);
        stroke_line(window, point(px(gx0 + d), px(gy0)), point(px(gx0 + d), px(gy0 + span)), 1.1, line_col);
    }

    let star_col: gpui::Hsla = rgb(GM_STAR_DOT_RGB).into();
    let sr = (cell * 0.12).clamp(2.5, 4.5);
    for &(sc, srow) in &GM_STAR_POINTS {
        fill_circle(window, gx0 + sc as f32 * cell, gy0 + srow as f32 * cell, sr, star_col);
    }

    let fcol: gpui::Hsla = rgb(GM_FORBIDDEN_RGB).into();
    let fr = cell * 0.20;
    for &fcell in &st.gomoku_forbidden_cells {
        if (0..225).contains(&fcell) {
            let (vc, vr) = gm_cell_to_vis(fcell as usize, st.flipped);
            let cx = gx0 + vc as f32 * cell;
            let cy = gy0 + vr as f32 * cell;
            stroke_line(window, point(px(cx - fr), px(cy - fr)), point(px(cx + fr), px(cy + fr)), 1.6, fcol);
            stroke_line(window, point(px(cx + fr), px(cy - fr)), point(px(cx - fr), px(cy + fr)), 1.6, fcol);
        }
    }

    let stone_r = cell * 0.44;
    for (idx, &v) in st.gomoku_board.iter().take(225).enumerate() {
        if v == 0 {
            continue;
        }
        let (vc, vr) = gm_cell_to_vis(idx, st.flipped);
        let cx = gx0 + vc as f32 * cell;
        let cy = gy0 + vr as f32 * cell;
        fill_circle(window, cx + 1.4, cy + 1.8, stone_r, rgba(0x00000055).into());
        if v > 0 {
            fill_circle(window, cx, cy, stone_r, rgb(0x161619).into());
            stroke_circle(window, cx, cy, stone_r, 1.0, rgba(0xffffff2e).into());
            fill_circle(window, cx - stone_r * 0.28, cy - stone_r * 0.28, stone_r * 0.22, rgba(0xffffff38).into());
        } else {
            fill_circle(window, cx, cy, stone_r, rgb(0xF4F4F6).into());
            stroke_circle(window, cx, cy, stone_r, 1.1, rgba(0x00000044).into());
        }
    }

    if let Some(last) = st.gomoku_moves.last()
        && (0..225).contains(&last.cell)
    {
        let (vc, vr) = gm_cell_to_vis(last.cell as usize, st.flipped);
        fill_circle(
            window,
            gx0 + vc as f32 * cell,
            gy0 + vr as f32 * cell,
            (cell * 0.14).clamp(3.0, 5.5),
            rgb(XQ_LAST_MOVE_RGB).into(),
        );
    }

    if st.gomoku_winning_line.len() >= 2 {
        let first = st.gomoku_winning_line[0];
        let last = *st.gomoku_winning_line.last().unwrap();
        if (0..225).contains(&first) && (0..225).contains(&last) {
            let (c0, r0) = gm_cell_to_vis(first as usize, st.flipped);
            let (c1, r1) = gm_cell_to_vis(last as usize, st.flipped);
            stroke_line(
                window,
                point(px(gx0 + c0 as f32 * cell), px(gy0 + r0 as f32 * cell)),
                point(px(gx0 + c1 as f32 * cell), px(gy0 + r1 as f32 * cell)),
                (cell * 0.13).clamp(3.0, 5.5),
                rgb(GM_WIN_LINE_RGB).into(),
            );
        }
    }

    if st.assist_allowed
        && let Some(best) = st.candidates.first()
        && (0..225).contains(&best.to_sq)
    {
        let (vc, vr) = gm_cell_to_vis(best.to_sq as usize, st.flipped);
        stroke_circle(
            window,
            gx0 + vc as f32 * cell,
            gy0 + vr as f32 * cell,
            stone_r * 0.85,
            2.4,
            rgb(if accent_rgb != 0 { accent_rgb } else { XQ_HINT_ARROW_RGB }).into(),
        );
    }
}

pub fn render_winrate_spark(curve: Vec<f64>, accent_rgb: u32) -> gpui::Div {
    div()
        .w_full()
        .h(px(64.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let ox: f32 = bounds.origin.x.into();
                    let oy: f32 = bounds.origin.y.into();
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();
                    window.paint_quad(fill(bounds, rgb(0x121212)));
                    stroke_line(
                        window,
                        point(px(ox), px(oy + h * 0.5)),
                        point(px(ox + w), px(oy + h * 0.5)),
                        1.0,
                        rgba(0xffffff24).into(),
                    );
                    if curve.len() >= 2 {
                        let mut pb = PathBuilder::stroke(px(2.0));
                        let n = (curve.len() - 1) as f32;
                        for (i, &wr) in curve.iter().enumerate() {
                            let x = ox + (i as f32 / n) * w;
                            let y = oy + (1.0 - wr.clamp(0.0, 1.0) as f32) * (h - 6.0) + 3.0;
                            if i == 0 {
                                pb.move_to(point(px(x), px(y)));
                            } else {
                                pb.line_to(point(px(x), px(y)));
                            }
                        }
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, rgb(accent_rgb));
                        }
                    }
                },
            )
            .size_full(),
        )
}
