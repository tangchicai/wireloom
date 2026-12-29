//! Shared pure-data UI helpers & Pure Neutral Obsidian board color palette
//! for Yijie Xiangqi (9x10) and Gomoku (15x15) across Iced, GTK4, and GPUI.
//!
//! Zero rules/AI logic lives here — only display labels, coordinate transforms, and colors.

/// Restrained matte parchment/wood palette for Xiangqi (crisp on Pure Neutral Obsidian `#0D0D0D/#171717`).
pub const XQ_BOARD_BG_RGB: u32 = 0xD8C39E;
pub const XQ_BOARD_FRAME_RGB: u32 = 0x262626;
pub const XQ_GRID_LINE_RGB: u32 = 0x5C4428;
pub const XQ_RIVER_TEXT_RGB: u32 = 0x6E5333;
pub const XQ_PIECE_FILL_RGB: u32 = 0xF5EBD6;
pub const XQ_PIECE_HIDDEN_RED_RGB: u32 = 0x5A2323;
pub const XQ_PIECE_HIDDEN_BLACK_RGB: u32 = 0x25282E;
pub const XQ_RED_INK_RGB: u32 = 0xB91C1C;
pub const XQ_BLACK_INK_RGB: u32 = 0x18181B;
pub const XQ_LAST_MOVE_RGB: u32 = 0xD97706;
pub const XQ_SELECT_RING_RGB: u32 = 0x22C55E;
pub const XQ_HINT_ARROW_RGB: u32 = 0x10B981;

/// Restrained matte warm-wood palette for Gomoku 15x15.
pub const GM_BOARD_BG_RGB: u32 = 0xCFAF7E;
pub const GM_GRID_LINE_RGB: u32 = 0x4A3720;
pub const GM_STAR_DOT_RGB: u32 = 0x3A2A17;
pub const GM_WIN_LINE_RGB: u32 = 0xEF4444;
pub const GM_FORBIDDEN_RGB: u32 = 0xDC2626;

/// Original slot piece types for Semi-Blind/Full-Blind corner badge display.
pub const XQ_SLOT_TYPE: [u8; 90] = {
    let mut s = [0u8; 90];
    let back: [u8; 9] = [5, 4, 3, 2, 1, 2, 3, 4, 5];
    let mut c = 0;
    while c < 9 {
        s[c] = back[c];
        s[81 + c] = back[c];
        c += 1;
    }
    s[19] = 6;
    s[25] = 6;
    s[64] = 6;
    s[70] = 6;
    let mut p = 0;
    while p < 9 {
        s[27 + p] = 7;
        s[54 + p] = 7;
        p += 2;
    }
    s
};

pub fn xq_piece_char(piece_code: i32) -> &'static str {
    let mag = piece_code.abs();
    let is_red = piece_code > 0;
    if mag < 10 {
        return "暗";
    }
    let typ = mag - 10;
    match (is_red, typ) {
        (true, 1) => "帅",
        (true, 2) => "仕",
        (true, 3) => "相",
        (true, 4) => "马",
        (true, 5) => "车",
        (true, 6) => "炮",
        (true, 7) => "兵",
        (false, 1) => "将",
        (false, 2) => "士",
        (false, 3) => "象",
        (false, 4) => "马",
        (false, 5) => "车",
        (false, 6) => "炮",
        (false, 7) => "卒",
        _ => "",
    }
}

pub fn xq_slot_corner_char(sq: usize, is_red: bool) -> &'static str {
    if sq >= 90 {
        return "";
    }
    let typ = XQ_SLOT_TYPE[sq];
    match (is_red, typ) {
        (true, 1) => "帅",
        (true, 2) => "仕",
        (true, 3) => "相",
        (true, 4) => "马",
        (true, 5) => "车",
        (true, 6) => "炮",
        (true, 7) => "兵",
        (false, 1) => "将",
        (false, 2) => "士",
        (false, 3) => "象",
        (false, 4) => "马",
        (false, 5) => "车",
        (false, 6) => "炮",
        (false, 7) => "卒",
        _ => "",
    }
}

pub fn move_grade_badge(grade: i32) -> (&'static str, u32) {
    match grade {
        0 => ("好手", 0x22C55E),
        1 => ("稳健", 0xA3A3A3),
        2 => ("缓手", 0xF59E0B),
        _ => ("失误", 0xEF4444),
    }
}

/// Converts Xiangqi board square (0..90) to visual grid `(col, row)` respecting `flipped`.
#[inline]
pub fn xq_sq_to_vis(sq: usize, flipped: bool) -> (usize, usize) {
    let r = sq / 9;
    let c = sq % 9;
    if flipped { (8 - c, 9 - r) } else { (c, r) }
}

/// Converts visual grid `(col, row)` to Xiangqi square (0..90) respecting `flipped`.
#[inline]
pub fn xq_vis_to_sq(col: usize, row: usize, flipped: bool) -> usize {
    let (c, r) = if flipped { (8 - col, 9 - row) } else { (col, row) };
    r * 9 + c
}

/// Converts Gomoku cell (0..225) to visual grid `(col, row)` respecting `flipped`.
#[inline]
pub fn gm_cell_to_vis(cell: usize, flipped: bool) -> (usize, usize) {
    let r = cell / 15;
    let c = cell % 15;
    if flipped { (14 - c, 14 - r) } else { (c, r) }
}

/// Converts visual grid `(col, row)` to Gomoku cell (0..225) respecting `flipped`.
#[inline]
pub fn gm_vis_to_cell(col: usize, row: usize, flipped: bool) -> usize {
    let (c, r) = if flipped { (14 - col, 14 - row) } else { (col, row) };
    r * 15 + c
}

/// Standard 15x15 Gomoku star-point intersections (tengen + 4 corner hoshi).
pub const GM_STAR_POINTS: [(usize, usize); 5] = [(3, 3), (3, 11), (7, 7), (11, 3), (11, 11)];
