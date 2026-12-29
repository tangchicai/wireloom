//! Pure-Rust vector Canvas renderers for Yijie Xiangqi (9x10), Gomoku (15x15),
//! and Win-Rate Sparkline in `wireloom-ui-iced`.
//! Zero game rules or AI logic lives here — renders strictly from `ipc::GameStateSnapshot`.

use iced::widget::canvas::{self, Canvas, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, alignment, mouse};
use wireloom_proto::ipc::v1 as ipc;
use wireloom_ui_common::games_ui::{
    GM_BOARD_BG_RGB, GM_FORBIDDEN_RGB, GM_GRID_LINE_RGB, GM_STAR_POINTS, GM_STAR_DOT_RGB,
    GM_WIN_LINE_RGB, XQ_BLACK_INK_RGB, XQ_BOARD_BG_RGB, XQ_BOARD_FRAME_RGB, XQ_GRID_LINE_RGB,
    XQ_HINT_ARROW_RGB, XQ_LAST_MOVE_RGB, XQ_PIECE_FILL_RGB, XQ_PIECE_HIDDEN_BLACK_RGB,
    XQ_PIECE_HIDDEN_RED_RGB, XQ_RED_INK_RGB, XQ_RIVER_TEXT_RGB, XQ_SELECT_RING_RGB,
    gm_cell_to_vis, gm_vis_to_cell, xq_piece_char, xq_slot_corner_char, xq_sq_to_vis,
    xq_vis_to_sq,
};

fn rgb_u32(hex: u32) -> Color {
    Color::from_rgb8(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

#[derive(Clone, Debug)]
pub enum GameBoardEvent {
    XiangqiClickSquare(i32),
    GomokuClickCell(i32),
}

pub struct GameBoardCanvas<'a> {
    pub state: &'a ipc::GameStateSnapshot,
    pub selected_sq: Option<i32>,
    pub accent_rgb: u32,
}

impl<'a> canvas::Program<GameBoardEvent> for GameBoardCanvas<'a> {
    type State = ();

    fn update(
        &self,
        _state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<GameBoardEvent>> {
        let canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event else {
            return None;
        };
        let pos = cursor.position_in(bounds)?;
        if self.state.active_game == "gomoku" {
            let side = bounds.width.min(bounds.height).max(80.0);
            let ox = (bounds.width - side) * 0.5;
            let oy = (bounds.height - side) * 0.5;
            let pad = side * 0.055;
            let cell = (side - pad * 2.0) / 14.0;
            let col = ((pos.x - (ox + pad)) / cell).round() as i32;
            let row = ((pos.y - (oy + pad)) / cell).round() as i32;
            if (0..15).contains(&col) && (0..15).contains(&row) {
                let idx = gm_vis_to_cell(col as usize, row as usize, self.state.flipped) as i32;
                return Some(canvas::Action::publish(GameBoardEvent::GomokuClickCell(idx)).and_capture());
            }
        } else {
            // Xiangqi 9x10 aspect ratio (9 cols x 10 rows -> 8x9 intervals + padding)
            let cell = (bounds.width / 9.4).min(bounds.height / 10.4).max(16.0);
            let bw = cell * 8.0;
            let bh = cell * 9.0;
            let ox = (bounds.width - bw) * 0.5;
            let oy = (bounds.height - bh) * 0.5;
            let col = ((pos.x - ox) / cell).round() as i32;
            let row = ((pos.y - oy) / cell).round() as i32;
            if (0..9).contains(&col) && (0..10).contains(&row) {
                let sq = xq_vis_to_sq(col as usize, row as usize, self.state.flipped) as i32;
                return Some(canvas::Action::publish(GameBoardEvent::XiangqiClickSquare(sq)).and_capture());
            }
        }
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        if self.state.active_game == "gomoku" {
            draw_gomoku(&mut frame, bounds.size(), self.state, self.accent_rgb);
        } else {
            draw_xiangqi(&mut frame, bounds.size(), self.state, self.selected_sq, self.accent_rgb);
        }
        vec![frame.into_geometry()]
    }
}

fn draw_xiangqi(
    frame: &mut Frame,
    size: Size,
    st: &ipc::GameStateSnapshot,
    selected_sq: Option<i32>,
    accent_rgb: u32,
) {
    let cell = (size.width / 9.4).min(size.height / 10.4).max(16.0);
    let bw = cell * 8.0;
    let bh = cell * 9.0;
    let ox = (size.width - bw) * 0.5;
    let oy = (size.height - bh) * 0.5;
    let margin = cell * 0.58;

    // Outer frame & warm matte parchment board
    frame.fill_rectangle(
        Point::new(ox - margin - 4.0, oy - margin - 4.0),
        Size::new(bw + (margin + 4.0) * 2.0, bh + (margin + 4.0) * 2.0),
        rgb_u32(XQ_BOARD_FRAME_RGB),
    );
    frame.fill_rectangle(
        Point::new(ox - margin, oy - margin),
        Size::new(bw + margin * 2.0, bh + margin * 2.0),
        rgb_u32(XQ_BOARD_BG_RGB),
    );

    let line_col = rgb_u32(XQ_GRID_LINE_RGB);
    let grid_stroke = Stroke::default().with_color(line_col).with_width(1.2);
    let border_stroke = Stroke::default().with_color(line_col).with_width(2.0);

    // Outer border rectangle
    frame.stroke(
        &Path::rectangle(Point::new(ox, oy), Size::new(bw, bh)),
        border_stroke,
    );

    // Horizontal lines (rows 0..=9)
    for r in 0..10 {
        let y = oy + r as f32 * cell;
        frame.stroke(
            &Path::line(Point::new(ox, y), Point::new(ox + bw, y)),
            grid_stroke,
        );
    }

    // Vertical lines (cols 0..=8, split across the river for inner cols 1..=7)
    for c in 0..9 {
        let x = ox + c as f32 * cell;
        if c == 0 || c == 8 {
            frame.stroke(
                &Path::line(Point::new(x, oy), Point::new(x, oy + bh)),
                grid_stroke,
            );
        } else {
            frame.stroke(
                &Path::line(Point::new(x, oy), Point::new(x, oy + 4.0 * cell)),
                grid_stroke,
            );
            frame.stroke(
                &Path::line(Point::new(x, oy + 5.0 * cell), Point::new(x, oy + bh)),
                grid_stroke,
            );
        }
    }

    // Palace diagonals (top & bottom)
    for &(r0, r1) in &[(0.0f32, 2.0f32), (7.0f32, 9.0f32)] {
        frame.stroke(
            &Path::line(
                Point::new(ox + 3.0 * cell, oy + r0 * cell),
                Point::new(ox + 5.0 * cell, oy + r1 * cell),
            ),
            grid_stroke,
        );
        frame.stroke(
            &Path::line(
                Point::new(ox + 5.0 * cell, oy + r0 * cell),
                Point::new(ox + 3.0 * cell, oy + r1 * cell),
            ),
            grid_stroke,
        );
    }

    // River labels
    let river_y = oy + 4.5 * cell;
    let river_size = (cell * 0.42).clamp(11.0, 24.0);
    let (left_lbl, right_lbl) = if st.flipped {
        ("汉  界", "楚  河")
    } else {
        ("楚  河", "汉  界")
    };
    frame.fill_text(Text {
        content: left_lbl.into(),
        position: Point::new(ox + 2.0 * cell, river_y),
        color: rgb_u32(XQ_RIVER_TEXT_RGB),
        size: river_size.into(),
        align_x: alignment::Horizontal::Center.into(),
        align_y: alignment::Vertical::Center,
        ..Text::default()
    });
    frame.fill_text(Text {
        content: right_lbl.into(),
        position: Point::new(ox + 6.0 * cell, river_y),
        color: rgb_u32(XQ_RIVER_TEXT_RGB),
        size: river_size.into(),
        align_x: alignment::Horizontal::Center.into(),
        align_y: alignment::Vertical::Center,
        ..Text::default()
    });

    // Last-move highlight squares
    if let Some(last) = st.xiangqi_moves.last() {
        let last_col = rgb_u32(XQ_LAST_MOVE_RGB);
        for sq in [last.from_sq, last.to_sq] {
            if (0..90).contains(&sq) {
                let (vc, vr) = xq_sq_to_vis(sq as usize, st.flipped);
                let cx = ox + vc as f32 * cell;
                let cy = oy + vr as f32 * cell;
                let r = cell * 0.47;
                frame.stroke(
                    &Path::rectangle(Point::new(cx - r, cy - r), Size::new(r * 2.0, r * 2.0)),
                    Stroke::default().with_color(last_col).with_width(2.2),
                );
            }
        }
    }

    // Selected square ring
    if let Some(sel) = selected_sq
        && (0..90).contains(&sel)
    {
        let (vc, vr) = xq_sq_to_vis(sel as usize, st.flipped);
        let cx = ox + vc as f32 * cell;
        let cy = oy + vr as f32 * cell;
        frame.stroke(
            &Path::circle(Point::new(cx, cy), cell * 0.47),
            Stroke::default()
                .with_color(rgb_u32(XQ_SELECT_RING_RGB))
                .with_width(2.8),
        );
    }

    // Pieces
    let piece_r = cell * 0.42;
    let font_sz = (cell * 0.46).clamp(11.0, 28.0);
    let corner_sz = (cell * 0.21).clamp(8.0, 12.0);
    for (sq, &pc) in st.xiangqi_board.iter().take(90).enumerate() {
        if pc == 0 {
            continue;
        }
        let (vc, vr) = xq_sq_to_vis(sq, st.flipped);
        let center = Point::new(ox + vc as f32 * cell, oy + vr as f32 * cell);
        let is_red = pc > 0;
        let is_hidden = pc.abs() < 10;

        // Subtle shadow
        frame.fill(
            &Path::circle(Point::new(center.x + 1.2, center.y + 1.8), piece_r),
            Color::from_rgba(0.0, 0.0, 0.0, 0.30),
        );

        let fill_col = if is_hidden {
            if is_red {
                rgb_u32(XQ_PIECE_HIDDEN_RED_RGB)
            } else {
                rgb_u32(XQ_PIECE_HIDDEN_BLACK_RGB)
            }
        } else {
            rgb_u32(XQ_PIECE_FILL_RGB)
        };
        let ink_col = if is_hidden {
            Color::from_rgb8(0xF5, 0xEB, 0xD6)
        } else if is_red {
            rgb_u32(XQ_RED_INK_RGB)
        } else {
            rgb_u32(XQ_BLACK_INK_RGB)
        };

        frame.fill(&Path::circle(center, piece_r), fill_col);
        frame.stroke(
            &Path::circle(center, piece_r),
            Stroke::default().with_color(ink_col).with_width(1.8),
        );
        frame.stroke(
            &Path::circle(center, piece_r * 0.84),
            Stroke::default()
                .with_color(Color { a: 0.45, ..ink_col })
                .with_width(1.0),
        );

        frame.fill_text(Text {
            content: xq_piece_char(pc).into(),
            position: center,
            color: ink_col,
            size: font_sz.into(),
            align_x: alignment::Horizontal::Center.into(),
            align_y: alignment::Vertical::Center,
            ..Text::default()
        });

        // Semi-blind / Full-blind corner badge showing original slot piece type
        if is_hidden {
            let badge = xq_slot_corner_char(sq, is_red);
            if !badge.is_empty() {
                frame.fill_text(Text {
                    content: badge.into(),
                    position: Point::new(center.x + piece_r * 0.48, center.y - piece_r * 0.48),
                    color: Color::from_rgba(1.0, 0.92, 0.72, 0.90),
                    size: corner_sz.into(),
                    align_x: alignment::Horizontal::Center.into(),
                    align_y: alignment::Vertical::Center,
                    ..Text::default()
                });
            }
        }
    }

    // Top AI Candidate Preview Arrow (only when assist is allowed)
    if st.assist_allowed
        && let Some(best) = st.candidates.first()
        && (0..90).contains(&best.from_sq)
        && (0..90).contains(&best.to_sq)
    {
        let (fc, fr) = xq_sq_to_vis(best.from_sq as usize, st.flipped);
        let (tc, tr) = xq_sq_to_vis(best.to_sq as usize, st.flipped);
        let p0 = Point::new(ox + fc as f32 * cell, oy + fr as f32 * cell);
        let p1 = Point::new(ox + tc as f32 * cell, oy + tr as f32 * cell);
        let arrow_col = Color {
            a: 0.85,
            ..rgb_u32(if accent_rgb != 0 {
                accent_rgb
            } else {
                XQ_HINT_ARROW_RGB
            })
        };
        draw_arrow(frame, p0, p1, arrow_col, (cell * 0.10).clamp(3.0, 6.0));
    }
}

fn draw_arrow(frame: &mut Frame, from: Point, to: Point, color: Color, width: f32) {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 4.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let head = (width * 3.0).clamp(10.0, 18.0);
    let shaft_end = Point::new(to.x - ux * head * 0.7, to.y - uy * head * 0.7);
    frame.stroke(
        &Path::line(from, shaft_end),
        Stroke::default().with_color(color).with_width(width),
    );
    let px = -uy;
    let py = ux;
    let left = Point::new(to.x - ux * head + px * head * 0.52, to.y - uy * head + py * head * 0.52);
    let right = Point::new(to.x - ux * head - px * head * 0.52, to.y - uy * head - py * head * 0.52);
    let tri = Path::new(|b| {
        b.move_to(to);
        b.line_to(left);
        b.line_to(right);
        b.close();
    });
    frame.fill(&tri, color);
}

fn draw_gomoku(frame: &mut Frame, size: Size, st: &ipc::GameStateSnapshot, accent_rgb: u32) {
    let side = size.width.min(size.height).max(80.0);
    let ox = (size.width - side) * 0.5;
    let oy = (size.height - side) * 0.5;
    let pad = side * 0.055;
    let cell = (side - pad * 2.0) / 14.0;
    let gx0 = ox + pad;
    let gy0 = oy + pad;
    let span = cell * 14.0;

    // Frame + matte warm wood surface
    frame.fill_rectangle(
        Point::new(ox, oy),
        Size::new(side, side),
        rgb_u32(GM_BOARD_BG_RGB),
    );
    frame.stroke(
        &Path::rectangle(Point::new(ox + 1.0, oy + 1.0), Size::new(side - 2.0, side - 2.0)),
        Stroke::default().with_color(rgb_u32(XQ_BOARD_FRAME_RGB)).with_width(2.0),
    );

    let grid_stroke = Stroke::default()
        .with_color(rgb_u32(GM_GRID_LINE_RGB))
        .with_width(1.1);
    for i in 0..15 {
        let d = i as f32 * cell;
        frame.stroke(
            &Path::line(Point::new(gx0, gy0 + d), Point::new(gx0 + span, gy0 + d)),
            grid_stroke,
        );
        frame.stroke(
            &Path::line(Point::new(gx0 + d, gy0), Point::new(gx0 + d, gy0 + span)),
            grid_stroke,
        );
    }

    // 5 Star points (hoshi)
    let star_r = (cell * 0.12).clamp(2.5, 4.5);
    for &(sc, sr) in &GM_STAR_POINTS {
        frame.fill(
            &Path::circle(
                Point::new(gx0 + sc as f32 * cell, gy0 + sr as f32 * cell),
                star_r,
            ),
            rgb_u32(GM_STAR_DOT_RGB),
        );
    }

    // Renju forbidden markers (subtle red × for Black)
    let fcol = Color { a: 0.72, ..rgb_u32(GM_FORBIDDEN_RGB) };
    let fr = cell * 0.20;
    for &fcell in &st.gomoku_forbidden_cells {
        if (0..225).contains(&fcell) {
            let (vc, vr) = gm_cell_to_vis(fcell as usize, st.flipped);
            let cx = gx0 + vc as f32 * cell;
            let cy = gy0 + vr as f32 * cell;
            let fstroke = Stroke::default().with_color(fcol).with_width(1.6);
            frame.stroke(&Path::line(Point::new(cx - fr, cy - fr), Point::new(cx + fr, cy + fr)), fstroke);
            frame.stroke(&Path::line(Point::new(cx + fr, cy - fr), Point::new(cx - fr, cy + fr)), fstroke);
        }
    }

    // Stones (Black with subtle rim highlight, White with soft 3D shadow)
    let stone_r = cell * 0.44;
    for (idx, &v) in st.gomoku_board.iter().take(225).enumerate() {
        if v == 0 {
            continue;
        }
        let (vc, vr) = gm_cell_to_vis(idx, st.flipped);
        let center = Point::new(gx0 + vc as f32 * cell, gy0 + vr as f32 * cell);

        // Soft drop shadow
        frame.fill(
            &Path::circle(Point::new(center.x + 1.4, center.y + 1.8), stone_r),
            Color::from_rgba(0.0, 0.0, 0.0, 0.34),
        );
        if v > 0 {
            // Black stone + subtle specular highlight & contour
            frame.fill(&Path::circle(center, stone_r), Color::from_rgb8(0x16, 0x16, 0x19));
            frame.stroke(
                &Path::circle(center, stone_r),
                Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.18))
                    .with_width(1.0),
            );
            frame.fill(
                &Path::circle(
                    Point::new(center.x - stone_r * 0.28, center.y - stone_r * 0.28),
                    stone_r * 0.24,
                ),
                Color::from_rgba(1.0, 1.0, 1.0, 0.22),
            );
        } else {
            // White stone + soft shadow rim
            frame.fill(&Path::circle(center, stone_r), Color::from_rgb8(0xF4, 0xF4, 0xF6));
            frame.stroke(
                &Path::circle(center, stone_r),
                Stroke::default()
                    .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.28))
                    .with_width(1.1),
            );
            frame.fill(
                &Path::circle(
                    Point::new(center.x - stone_r * 0.26, center.y - stone_r * 0.26),
                    stone_r * 0.26,
                ),
                Color::from_rgba(1.0, 1.0, 1.0, 0.85),
            );
        }
    }

    // Last move highlight marker
    if let Some(last) = st.gomoku_moves.last()
        && (0..225).contains(&last.cell)
    {
        let (vc, vr) = gm_cell_to_vis(last.cell as usize, st.flipped);
        let center = Point::new(gx0 + vc as f32 * cell, gy0 + vr as f32 * cell);
        frame.fill(
            &Path::circle(center, (cell * 0.14).clamp(3.0, 5.5)),
            rgb_u32(XQ_LAST_MOVE_RGB),
        );
    }

    // Five-in-a-row winning line highlight
    if st.gomoku_winning_line.len() >= 2 {
        let first = st.gomoku_winning_line[0];
        let last = *st.gomoku_winning_line.last().unwrap();
        if (0..225).contains(&first) && (0..225).contains(&last) {
            let (c0, r0) = gm_cell_to_vis(first as usize, st.flipped);
            let (c1, r1) = gm_cell_to_vis(last as usize, st.flipped);
            let p0 = Point::new(gx0 + c0 as f32 * cell, gy0 + r0 as f32 * cell);
            let p1 = Point::new(gx0 + c1 as f32 * cell, gy0 + r1 as f32 * cell);
            frame.stroke(
                &Path::line(p0, p1),
                Stroke::default()
                    .with_color(rgb_u32(GM_WIN_LINE_RGB))
                    .with_width((cell * 0.13).clamp(3.0, 5.5)),
            );
        }
    }

    // Top AI Candidate ring (when assist allowed)
    if st.assist_allowed
        && let Some(best) = st.candidates.first()
        && (0..225).contains(&best.to_sq)
    {
        let (vc, vr) = gm_cell_to_vis(best.to_sq as usize, st.flipped);
        let center = Point::new(gx0 + vc as f32 * cell, gy0 + vr as f32 * cell);
        frame.stroke(
            &Path::circle(center, stone_r * 0.85),
            Stroke::default()
                .with_color(rgb_u32(if accent_rgb != 0 {
                    accent_rgb
                } else {
                    XQ_HINT_ARROW_RGB
                }))
                .with_width(2.4),
        );
    }
}

/// Compact vector Win-Rate Sparkline for Review & Assist panels.
pub struct WinRateSparkCanvas<'a> {
    pub curve: &'a [f64],
    pub accent_rgb: u32,
}

impl<'a> canvas::Program<()> for WinRateSparkCanvas<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::from_rgb8(0x12, 0x12, 0x12));
        // 50% midline
        frame.stroke(
            &Path::line(Point::new(0.0, h * 0.5), Point::new(w, h * 0.5)),
            Stroke::default()
                .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.14))
                .with_width(1.0),
        );
        if self.curve.len() >= 2 {
            let n = (self.curve.len() - 1) as f32;
            let path = Path::new(|b| {
                for (i, &wr) in self.curve.iter().enumerate() {
                    let x = (i as f32 / n) * w;
                    let y = (1.0 - wr.clamp(0.0, 1.0) as f32) * (h - 6.0) + 3.0;
                    if i == 0 {
                        b.move_to(Point::new(x, y));
                    } else {
                        b.line_to(Point::new(x, y));
                    }
                }
            });
            frame.stroke(
                &path,
                Stroke::default()
                    .with_color(rgb_u32(self.accent_rgb))
                    .with_width(2.0),
            );
        }
        vec![frame.into_geometry()]
    }
}

pub fn game_board_widget<'a>(
    state: &'a ipc::GameStateSnapshot,
    selected_sq: Option<i32>,
    accent_rgb: u32,
) -> Element<'a, GameBoardEvent> {
    Canvas::new(GameBoardCanvas {
        state,
        selected_sq,
        accent_rgb,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

pub fn winrate_spark_widget<'a>(curve: &'a [f64], accent_rgb: u32) -> Element<'a, ()> {
    Canvas::new(WinRateSparkCanvas { curve, accent_rgb })
        .width(Length::Fill)
        .height(Length::Fixed(64.0))
        .into()
}
