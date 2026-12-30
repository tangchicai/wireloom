use serde::{Deserialize, Serialize};

pub const BOARD_SIZE: usize = 15;
pub const BOARD_CELLS: usize = BOARD_SIZE * BOARD_SIZE;
pub const BLACK: i32 = 1; // First mover
pub const WHITE: i32 = -1; // Second mover

const DIRS: [(i32, i32); 4] = [(0, 1), (1, 0), (1, 1), (1, -1)];
const COL_LETTERS: &[u8; 15] = b"ABCDEFGHIJKLMNO";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GomokuRuleSet {
    /// Freestyle Gomoku (default): 5 or more in a row wins, no forbidden moves.
    Freestyle = 0,
    /// Professional Renju rules for Black: Overline (>=6), Double-Three (三三), Double-Four (四四) forbidden.
    RenjuForbidden = 1,
}

impl GomokuRuleSet {
    pub const fn from_i32(v: i32) -> Self {
        if v == 1 {
            Self::RenjuForbidden
        } else {
            Self::Freestyle
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForbiddenKind {
    Overline,
    DoubleFour,
    DoubleThree,
}

impl ForbiddenKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overline => "长连禁手",
            Self::DoubleFour => "四四禁手",
            Self::DoubleThree => "三三禁手",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GomokuMoveRecord {
    pub cell: i32,
    pub side: i32,
    pub coord: String,
    pub ply: i32,
}

/// Compact Gomoku snapshot with stack-allocated `[i8; 225]` board.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GomokuSnapshot {
    pub rules: GomokuRuleSet,
    #[serde(with = "crate::serde_fixed_board")]
    pub board: [i8; BOARD_CELLS],
    pub side_to_move: i32,
    pub last_move: Option<GomokuMoveRecord>,
    pub is_over: bool,
    pub winner: i32,
    pub reason: String,
    pub winning_line: Vec<i32>,
    pub move_count: i32,
}

#[inline]
pub fn coord_name(cell: usize) -> String {
    let r = cell / BOARD_SIZE;
    let c = cell % BOARD_SIZE;
    let col = COL_LETTERS[c] as char;
    let row = BOARD_SIZE - r;
    format!("{col}{row}")
}

pub fn create_new_game(rules: GomokuRuleSet) -> GomokuSnapshot {
    GomokuSnapshot {
        rules,
        board: [0i8; BOARD_CELLS],
        side_to_move: BLACK,
        last_move: None,
        is_over: false,
        winner: 0,
        reason: String::new(),
        winning_line: Vec::new(),
        move_count: 0,
    }
}

#[inline]
fn in_bounds(r: i32, c: i32) -> bool {
    (0..BOARD_SIZE as i32).contains(&r) && (0..BOARD_SIZE as i32).contains(&c)
}

#[inline]
fn cell_at(board: &[i8], r: i32, c: i32) -> i8 {
    if in_bounds(r, c) {
        board[(r as usize) * BOARD_SIZE + (c as usize)]
    } else {
        2 // sentinel out-of-bounds
    }
}

/// Zero-allocation contiguous stone run span through `(r, c)` along `(dr, dc)`.
/// Returns `(len, start_r, start_c, end_r, end_c)`.
#[inline]
fn line_span(board: &[i8], r: i32, c: i32, dr: i32, dc: i32, side: i8) -> (usize, i32, i32, i32, i32) {
    let mut sr = r;
    let mut sc = c;
    while cell_at(board, sr - dr, sc - dc) == side {
        sr -= dr;
        sc -= dc;
    }
    let mut er = r;
    let mut ec = c;
    while cell_at(board, er + dr, ec + dc) == side {
        er += dr;
        ec += dc;
    }
    let len = (er - sr).abs().max((ec - sc).abs()) as usize + 1;
    (len, sr, sc, er, ec)
}

/// Zero-allocation check whether `(orig_r, orig_c)` lies on the segment `(sr, sc)..=(er, ec)` along `(dr, dc)`.
#[inline]
fn span_contains(sr: i32, sc: i32, dr: i32, dc: i32, len: usize, orig_r: i32, orig_c: i32) -> bool {
    for k in 0..len as i32 {
        if sr + dr * k == orig_r && sc + dc * k == orig_c {
            return true;
        }
    }
    false
}

/// Zero-allocation fast win check used in Alpha-Beta search hot path!
#[inline]
pub fn has_winning_line(board: &[i8], cell: usize, side: i32, rules: GomokuRuleSet) -> bool {
    let r = (cell / BOARD_SIZE) as i32;
    let c = (cell % BOARD_SIZE) as i32;
    let s = side as i8;
    let exact_five = rules == GomokuRuleSet::RenjuForbidden && side == BLACK;
    for &(dr, dc) in &DIRS {
        let (len, _, _, _, _) = line_span(board, r, c, dr, dc, s);
        if exact_five {
            if len == 5 {
                return true;
            }
        } else if len >= 5 {
            return true;
        }
    }
    false
}

/// Checks if placing `side` at `cell` creates an exact 5 (or >=5 in Freestyle) and returns the winning line.
/// Allocates `Vec<i32>` ONLY on actual game-over win.
pub fn find_winning_line(
    board: &[i8],
    cell: usize,
    side: i32,
    rules: GomokuRuleSet,
) -> Option<Vec<i32>> {
    let r = (cell / BOARD_SIZE) as i32;
    let c = (cell % BOARD_SIZE) as i32;
    let s = side as i8;
    let exact_five = rules == GomokuRuleSet::RenjuForbidden && side == BLACK;
    for &(dr, dc) in &DIRS {
        let (len, sr, sc, _, _) = line_span(board, r, c, dr, dc, s);
        if (exact_five && len == 5) || (!exact_five && len >= 5) {
            let mut cells = Vec::with_capacity(len);
            for k in 0..len as i32 {
                cells.push((sr + dr * k) * BOARD_SIZE as i32 + (sc + dc * k));
            }
            return Some(cells);
        }
    }
    None
}

/// Zero-allocation strict recursive Renju forbidden-move detector for Black at empty square `cell`.
/// Checks in canonical Renju priority:
/// 1. Exact five (`len == 5`) overrides all forbidden rules (Black wins immediately!).
/// 2. Overline (`len >= 6` in any direction).
/// 3. Double-Four (two or more independent fours — including split fours on the same line).
/// 4. Double-Three (two or more true Open Threes — verified recursively).
pub fn check_renju_forbidden(board: &mut [i8], cell: usize) -> Option<ForbiddenKind> {
    check_renju_forbidden_depth(board, cell, 0)
}

fn check_renju_forbidden_depth(
    board: &mut [i8],
    cell: usize,
    depth: u8,
) -> Option<ForbiddenKind> {
    if board[cell] != 0 || depth > 8 {
        return None;
    }

    let r = (cell / BOARD_SIZE) as i32;
    let c = (cell % BOARD_SIZE) as i32;
    board[cell] = BLACK as i8;

    let mut has_exact_five = false;
    let mut has_overline = false;
    for &(dr, dc) in &DIRS {
        let (len, _, _, _, _) = line_span(board, r, c, dr, dc, BLACK as i8);
        if len == 5 {
            has_exact_five = true;
        } else if len >= 6 {
            has_overline = true;
        }
    }

    if has_exact_five {
        board[cell] = 0;
        return None;
    }
    if has_overline {
        board[cell] = 0;
        return Some(ForbiddenKind::Overline);
    }

    let mut four_count = 0usize;
    for &(dr, dc) in &DIRS {
        four_count += count_fours_in_dir(board, r, c, dr, dc);
        if four_count >= 2 {
            board[cell] = 0;
            return Some(ForbiddenKind::DoubleFour);
        }
    }

    let mut open_three_count = 0usize;
    for &(dr, dc) in &DIRS {
        if is_open_three_in_dir(board, r, c, dr, dc, depth + 1) {
            open_three_count += 1;
            if open_three_count >= 2 {
                board[cell] = 0;
                return Some(ForbiddenKind::DoubleThree);
            }
        }
    }

    board[cell] = 0;
    None
}

/// Zero-allocation stack-backed four counter along `(dr, dc)` when `board[r,c] == BLACK`.
fn count_fours_in_dir(board: &mut [i8], r: i32, c: i32, dr: i32, dc: i32) -> usize {
    let mut winning_empties = [(0i32, 0i32); 8];
    let mut win_len = 0usize;

    for step in -4..=4 {
        if step == 0 {
            continue;
        }
        let nr = r + dr * step;
        let nc = c + dc * step;
        if !in_bounds(nr, nc) {
            continue;
        }
        let idx = (nr as usize) * BOARD_SIZE + (nc as usize);
        if board[idx] != 0 {
            continue;
        }
        board[idx] = BLACK as i8;
        let (len, sr, sc, _, _) = line_span(board, nr, nc, dr, dc, BLACK as i8);
        board[idx] = 0;
        if len == 5 && span_contains(sr, sc, dr, dc, len, r, c) {
            if win_len < winning_empties.len() {
                winning_empties[win_len] = (nr, nc);
                win_len += 1;
            }
            if win_len >= 3 {
                return 2;
            }
        }
    }

    if win_len == 0 {
        return 0;
    }
    if win_len == 1 {
        return 1;
    }

    if win_len == 2 {
        let (r0, c0) = winning_empties[0];
        let (r1, c1) = winning_empties[1];
        let dist = (r1 - r0).abs().max((c1 - c0).abs());
        if dist == 5 {
            let mut all_black = true;
            for k in 1..5 {
                let mr = r0 + (r1 - r0) * k / 5;
                let mc = c0 + (c1 - c0) * k / 5;
                if cell_at(board, mr, mc) != BLACK as i8 {
                    all_black = false;
                    break;
                }
            }
            if all_black {
                return 1;
            }
        }
    }

    2
}

fn is_open_three_in_dir(board: &mut [i8], r: i32, c: i32, dr: i32, dc: i32, depth: u8) -> bool {
    if count_fours_in_dir(board, r, c, dr, dc) > 0 {
        return false;
    }

    for step in -4..=4 {
        if step == 0 {
            continue;
        }
        let qr = r + dr * step;
        let qc = c + dc * step;
        if !in_bounds(qr, qc) {
            continue;
        }
        let qidx = (qr as usize) * BOARD_SIZE + (qc as usize);
        if board[qidx] != 0 {
            continue;
        }

        board[qidx] = BLACK as i8;
        let forms_straight_four = is_straight_four_containing(board, qr, qc, r, c, dr, dc);
        board[qidx] = 0;

        if forms_straight_four && check_renju_forbidden_depth(board, qidx, depth).is_none() {
            return true;
        }
    }
    false
}

fn is_straight_four_containing(
    board: &mut [i8],
    qr: i32,
    qc: i32,
    orig_r: i32,
    orig_c: i32,
    dr: i32,
    dc: i32,
) -> bool {
    let (len, sr, sc, er, ec) = line_span(board, qr, qc, dr, dc, BLACK as i8);
    if len != 4 || !span_contains(sr, sc, dr, dc, len, orig_r, orig_c) {
        return false;
    }
    let fr = sr - dr;
    let fc = sc - dc;
    let lr = er + dr;
    let lc = ec + dc;

    if cell_at(board, fr, fc) != 0 || cell_at(board, lr, lc) != 0 {
        return false;
    }

    let fidx = (fr as usize) * BOARD_SIZE + (fc as usize);
    board[fidx] = BLACK as i8;
    let (flen, _, _, _, _) = line_span(board, fr, fc, dr, dc, BLACK as i8);
    board[fidx] = 0;
    if flen != 5 {
        return false;
    }

    let lidx = (lr as usize) * BOARD_SIZE + (lc as usize);
    board[lidx] = BLACK as i8;
    let (llen, _, _, _, _) = line_span(board, lr, lc, dr, dc, BLACK as i8);
    board[lidx] = 0;
    llen == 5
}

pub fn is_legal_move(
    board: &[i8],
    cell: usize,
    side: i32,
    rules: GomokuRuleSet,
) -> Result<(), ForbiddenKind> {
    if cell >= BOARD_CELLS || board[cell] != 0 {
        return Err(ForbiddenKind::Overline);
    }
    if rules == GomokuRuleSet::RenjuForbidden && side == BLACK {
        let mut scratch = [0i8; BOARD_CELLS];
        scratch.copy_from_slice(&board[..BOARD_CELLS]);
        if let Some(kind) = check_renju_forbidden(&mut scratch, cell) {
            return Err(kind);
        }
    }
    Ok(())
}

pub fn apply_move_to_new_snapshot(
    prev: &GomokuSnapshot,
    cell: usize,
) -> Result<GomokuSnapshot, String> {
    if prev.is_over {
        return Err("Game is already over".into());
    }
    if cell >= BOARD_CELLS || prev.board[cell] != 0 {
        return Err("Cell is occupied or out of range".into());
    }
    if let Err(fk) = is_legal_move(&prev.board, cell, prev.side_to_move, prev.rules) {
        return Err(format!("黑方禁手：{}", fk.label()));
    }

    let mut next = prev.clone();
    let side = prev.side_to_move;
    next.board[cell] = side as i8;
    next.move_count = prev.move_count + 1;
    next.last_move = Some(GomokuMoveRecord {
        cell: cell as i32,
        side,
        coord: coord_name(cell),
        ply: next.move_count,
    });

    if let Some(line) = find_winning_line(&next.board, cell, side, next.rules) {
        next.is_over = true;
        next.winner = side;
        next.reason = if side == BLACK {
            "黑方五连胜".into()
        } else {
            "白方五连胜".into()
        };
        next.winning_line = line;
    } else if next.move_count as usize >= BOARD_CELLS {
        next.is_over = true;
        next.winner = 0;
        next.reason = "平局（棋盘已满）".into();
    } else {
        next.side_to_move = -side;
    }

    Ok(next)
}

pub fn count_stones(board: &[i8]) -> (i32, i32) {
    let (mut b, mut w) = (0, 0);
    for &c in board.iter().take(BOARD_CELLS) {
        if c == BLACK as i8 {
            b += 1;
        } else if c == WHITE as i8 {
            w += 1;
        }
    }
    (b, w)
}

/// Returns all currently forbidden intersections for Black (for board subtle `×` markers in Renju mode).
pub fn list_forbidden_cells(board: &[i8], rules: GomokuRuleSet) -> Vec<i32> {
    if rules != GomokuRuleSet::RenjuForbidden {
        return Vec::new();
    }
    let mut scratch = [0i8; BOARD_CELLS];
    scratch.copy_from_slice(&board[..BOARD_CELLS]);
    let mut out = Vec::new();
    for cell in 0..BOARD_CELLS {
        if scratch[cell] != 0 {
            continue;
        }
        let r = (cell / BOARD_SIZE) as i32;
        let c = (cell % BOARD_SIZE) as i32;
        let mut near_black = false;
        'outer: for dr in -2..=2 {
            for dc in -2..=2 {
                if cell_at(&scratch, r + dr, c + dc) == BLACK as i8 {
                    near_black = true;
                    break 'outer;
                }
            }
        }
        if near_black && check_renju_forbidden(&mut scratch, cell).is_some() {
            out.push(cell as i32);
        }
    }
    out
}
