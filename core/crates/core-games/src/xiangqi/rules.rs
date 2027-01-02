use rand::Rng;

use super::models::{
    MoveDescription, MoveList, MoveUndo, PostMoveStatus, XiangqiMode, XiangqiMoveRecord,
    XiangqiSnapshot, XiangqiTier, consts::*,
};

const ORTH: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
const DIAG: [(i32, i32); 4] = [(-1, -1), (-1, 1), (1, -1), (1, 1)];
const KNIGHT: [(i32, i32); 8] = [
    (-2, -1),
    (-2, 1),
    (-1, -2),
    (-1, 2),
    (1, -2),
    (1, 2),
    (2, -1),
    (2, 1),
];

pub const TIERS: [XiangqiTier; 12] = [
    XiangqiTier { level: 0, name: "", depth: 1, time_ms: 100, samples: 1, jitter: 0 },
    XiangqiTier { level: 1, name: "初学", depth: 1, time_ms: 110, samples: 1, jitter: 340 },
    XiangqiTier { level: 2, name: "入门", depth: 2, time_ms: 170, samples: 2, jitter: 190 },
    XiangqiTier { level: 3, name: "业余", depth: 2, time_ms: 250, samples: 3, jitter: 90 },
    XiangqiTier { level: 4, name: "进阶", depth: 3, time_ms: 370, samples: 4, jitter: 42 },
    XiangqiTier { level: 5, name: "好手", depth: 3, time_ms: 520, samples: 5, jitter: 16 },
    XiangqiTier { level: 6, name: "强手", depth: 4, time_ms: 720, samples: 6, jitter: 0 },
    XiangqiTier { level: 7, name: "高手", depth: 4, time_ms: 980, samples: 8, jitter: 0 },
    XiangqiTier { level: 8, name: "大师", depth: 5, time_ms: 1300, samples: 10, jitter: 0 },
    XiangqiTier { level: 9, name: "特级", depth: 6, time_ms: 1750, samples: 12, jitter: 0 },
    XiangqiTier { level: 10, name: "巅峰", depth: 7, time_ms: 2350, samples: 16, jitter: 0 },
    XiangqiTier { level: 11, name: "宗师", depth: 8, time_ms: 3000, samples: 20, jitter: 0 },
];

pub const SLOT_TYPE: [i8; 90] = build_slot_type();
pub const SLOT_SIDE: [i8; 90] = build_slot_side();

const fn build_slot_type() -> [i8; 90] {
    let mut s = [0i8; 90];
    let back: [i8; 9] = [
        ROOK as i8,
        HORSE as i8,
        ELEPHANT as i8,
        ADVISOR as i8,
        KING as i8,
        ADVISOR as i8,
        ELEPHANT as i8,
        HORSE as i8,
        ROOK as i8,
    ];
    let mut c = 0;
    while c < 9 {
        s[c] = back[c];
        s[81 + c] = back[c];
        c += 1;
    }
    s[18 + 1] = CANNON as i8;
    s[18 + 7] = CANNON as i8;
    s[63 + 1] = CANNON as i8;
    s[63 + 7] = CANNON as i8;
    let mut p = 0;
    while p < 9 {
        s[27 + p] = PAWN as i8;
        s[54 + p] = PAWN as i8;
        p += 2;
    }
    s
}

const fn build_slot_side() -> [i8; 90] {
    let mut s = [0i8; 90];
    let mut c = 0;
    while c < 9 {
        s[c] = BLACK as i8;
        s[81 + c] = RED as i8;
        c += 1;
    }
    s[18 + 1] = BLACK as i8;
    s[18 + 7] = BLACK as i8;
    s[63 + 1] = RED as i8;
    s[63 + 7] = RED as i8;
    let mut p = 0;
    while p < 9 {
        s[27 + p] = BLACK as i8;
        s[54 + p] = RED as i8;
        p += 2;
    }
    s
}

#[inline]
pub fn get_tier(level: i32) -> XiangqiTier {
    TIERS[level.clamp(1, 11) as usize]
}

#[inline]
pub fn get_assist_level(opponent_level: i32) -> i32 {
    (opponent_level + 1).clamp(2, 11)
}

#[inline]
pub fn encode_move(from: usize, to: usize) -> i32 {
    ((from as i32) << 7) | ((to as i32) & 127)
}

#[inline]
pub fn move_from(mv: i32) -> usize {
    (mv >> 7) as usize
}

#[inline]
pub fn move_to(mv: i32) -> usize {
    (mv & 127) as usize
}

#[inline]
pub fn side_of(pc: i8) -> i32 {
    if pc > 0 { RED } else { BLACK }
}

#[inline]
pub fn is_hidden(pc: i8) -> bool {
    pc != 0 && pc.abs() < 10
}

pub fn piece_name(piece_type: i32, side: i32) -> &'static str {
    if (1..=7).contains(&piece_type) {
        if side == RED {
            RED_NAMES[piece_type as usize]
        } else {
            BLACK_NAMES[piece_type as usize]
        }
    } else {
        ""
    }
}

#[inline]
pub fn in_palace(side: i32, r: i32, c: i32) -> bool {
    if !(3..=5).contains(&c) {
        return false;
    }
    if side == RED {
        (7..=9).contains(&r)
    } else {
        (0..=2).contains(&r)
    }
}

#[inline]
pub fn in_own_half(side: i32, r: i32) -> bool {
    if side == RED { r >= 5 } else { r <= 4 }
}

pub fn coord_name(sq: usize) -> String {
    let f = FILE_LETTERS[sq % 9] as char;
    let rank = 9 - (sq / 9);
    format!("{f}{rank}")
}

#[inline]
pub fn effective_type(board: &[i8], sq: usize) -> i32 {
    let pc = board[sq];
    let mag = (pc as i32).abs();
    if mag >= 10 {
        mag - 10
    } else {
        SLOT_TYPE[sq] as i32
    }
}

pub fn make_initial_seen(mode: XiangqiMode) -> ([i32; 8], [i32; 8]) {
    let mut red = [0i32; 8];
    let mut black = [0i32; 8];
    if mode == XiangqiMode::Normal {
        for t in 1..=7 {
            red[t] = INITIAL_COUNTS[t];
            black[t] = INITIAL_COUNTS[t];
        }
    } else {
        red[KING as usize] = 1;
        black[KING as usize] = 1;
    }
    (red, black)
}

pub fn shuffle_slice<T, R: Rng + ?Sized>(slice: &mut [T], rng: &mut R) {
    for i in (1..slice.len()).rev() {
        let j = rng.gen_range(0..=i);
        slice.swap(i, j);
    }
}

fn fill_side_pool(dst: &mut [i8], side: i32) {
    const TYPES: [i8; 15] = [
        ROOK as i8,
        ROOK as i8,
        HORSE as i8,
        HORSE as i8,
        CANNON as i8,
        CANNON as i8,
        ADVISOR as i8,
        ADVISOR as i8,
        ELEPHANT as i8,
        ELEPHANT as i8,
        PAWN as i8,
        PAWN as i8,
        PAWN as i8,
        PAWN as i8,
        PAWN as i8,
    ];
    for i in 0..15 {
        dst[i] = (side as i8) * TYPES[i];
    }
}

pub fn create_new_game<R: Rng + ?Sized>(mode: XiangqiMode, rng: &mut R) -> XiangqiSnapshot {
    let mut b = [0i8; 90];
    let mut t = [0i8; 90];

    match mode {
        XiangqiMode::Normal => {
            for s in 0..90 {
                if SLOT_TYPE[s] == 0 {
                    continue;
                }
                b[s] = SLOT_SIDE[s] * (10 + SLOT_TYPE[s]);
            }
        }
        XiangqiMode::SemiBlind => {
            for s in 0..90 {
                if SLOT_TYPE[s] == 0 {
                    continue;
                }
                let sd = SLOT_SIDE[s];
                b[s] = sd * if SLOT_TYPE[s] == KING as i8 { 11 } else { SLOT_TYPE[s] };
            }
            let mut pool = [0i8; 15];
            let mut slots = [0usize; 15];
            for side in [RED, BLACK] {
                let mut slot_idx = 0;
                for i in 0..90 {
                    if SLOT_TYPE[i] != 0
                        && SLOT_TYPE[i] != KING as i8
                        && SLOT_SIDE[i] as i32 == side
                    {
                        slots[slot_idx] = i;
                        slot_idx += 1;
                    }
                }
                fill_side_pool(&mut pool, side);
                shuffle_slice(&mut pool, rng);
                for k in 0..15 {
                    t[slots[k]] = pool[k];
                }
            }
        }
        XiangqiMode::FullBlind => {
            let mut all_slots = [0usize; 30];
            let mut slot_count = 0;
            for s in 0..90 {
                if SLOT_TYPE[s] == 0 {
                    continue;
                }
                let zone = SLOT_SIDE[s];
                if SLOT_TYPE[s] == KING as i8 {
                    b[s] = zone * 11;
                } else {
                    b[s] = zone * SLOT_TYPE[s];
                    all_slots[slot_count] = s;
                    slot_count += 1;
                }
            }
            let mut all_pool = [0i8; 30];
            fill_side_pool(&mut all_pool[0..15], RED);
            fill_side_pool(&mut all_pool[15..30], BLACK);
            shuffle_slice(&mut all_pool, rng);
            for m in 0..30 {
                t[all_slots[m]] = all_pool[m];
            }
        }
    }

    let (seen_red, seen_black) = make_initial_seen(mode);
    XiangqiSnapshot {
        mode,
        board: b,
        truth: t,
        seen_red,
        seen_black,
        side_to_move: RED,
        last_move: None,
        is_over: false,
        winner: 0,
        reason: String::new(),
        in_check: false,
        self_exposed: false,
        no_progress_plies: 0,
    }
}

/// Zero-allocation pseudo-legal move generator writing into caller-supplied fixed buffer.
pub fn generate_pseudo_legal_moves(
    board: &[i8],
    side: i32,
    mode: XiangqiMode,
    output: &mut [i32; 128],
) -> usize {
    let mut count = 0usize;
    let restricted_ae = mode == XiangqiMode::Normal;

    for s in 0..90 {
        let pc = board[s];
        if pc == 0 || side_of(pc) != side {
            continue;
        }
        let mag = (pc as i32).abs();
        let hidden = mag < 10;
        let typ = if hidden {
            SLOT_TYPE[s] as i32
        } else {
            mag - 10
        };
        let r = (s / 9) as i32;
        let c = (s % 9) as i32;
        let move_base = (s as i32) << 7;

        match typ {
            ROOK => {
                for &(dr, dc) in &ORTH {
                    let mut nr = r + dr;
                    let mut nc = c + dc;
                    while (0..10).contains(&nr) && (0..9).contains(&nc) {
                        let idx = (nr * 9 + nc) as usize;
                        let q = board[idx];
                        if q == 0 {
                            output[count] = move_base | idx as i32;
                            count += 1;
                        } else {
                            if side_of(q) != side {
                                output[count] = move_base | idx as i32;
                                count += 1;
                            }
                            break;
                        }
                        nr += dr;
                        nc += dc;
                    }
                }
            }
            CANNON => {
                for &(dr, dc) in &ORTH {
                    let mut nr = r + dr;
                    let mut nc = c + dc;
                    let mut screen = false;
                    while (0..10).contains(&nr) && (0..9).contains(&nc) {
                        let idx = (nr * 9 + nc) as usize;
                        let q = board[idx];
                        if !screen {
                            if q == 0 {
                                output[count] = move_base | idx as i32;
                                count += 1;
                            } else {
                                screen = true;
                            }
                        } else if q != 0 {
                            if side_of(q) != side {
                                output[count] = move_base | idx as i32;
                                count += 1;
                            }
                            break;
                        }
                        nr += dr;
                        nc += dc;
                    }
                }
            }
            HORSE => {
                for &(dr, dc) in &KNIGHT {
                    let nr = r + dr;
                    let nc = c + dc;
                    if !(0..10).contains(&nr) || !(0..9).contains(&nc) {
                        continue;
                    }
                    let (lr, lc) = if dr == 2 || dr == -2 {
                        (r + (dr / 2), c)
                    } else {
                        (r, c + (dc / 2))
                    };
                    if board[(lr * 9 + lc) as usize] != 0 {
                        continue;
                    }
                    let idx = (nr * 9 + nc) as usize;
                    let q = board[idx];
                    if q == 0 || side_of(q) != side {
                        output[count] = move_base | idx as i32;
                        count += 1;
                    }
                }
            }
            ELEPHANT => {
                for &(dr, dc) in &DIAG {
                    let nr = r + dr * 2;
                    let nc = c + dc * 2;
                    if !(0..10).contains(&nr) || !(0..9).contains(&nc) {
                        continue;
                    }
                    if restricted_ae && !in_own_half(side, nr) {
                        continue;
                    }
                    if board[((r + dr) * 9 + (c + dc)) as usize] != 0 {
                        continue;
                    }
                    let idx = (nr * 9 + nc) as usize;
                    let q = board[idx];
                    if q == 0 || side_of(q) != side {
                        output[count] = move_base | idx as i32;
                        count += 1;
                    }
                }
            }
            ADVISOR => {
                for &(dr, dc) in &DIAG {
                    let nr = r + dr;
                    let nc = c + dc;
                    if !(0..10).contains(&nr) || !(0..9).contains(&nc) {
                        continue;
                    }
                    // In SemiBlind / FullBlind, an unflipped dark Advisor's first move must stay
                    // inside the Nine-Palace; once flipped, a revealed Advisor may leave the palace.
                    if (restricted_ae || hidden) && !in_palace(side, nr, nc) {
                        continue;
                    }
                    let idx = (nr * 9 + nc) as usize;
                    let q = board[idx];
                    if q == 0 || side_of(q) != side {
                        output[count] = move_base | idx as i32;
                        count += 1;
                    }
                }
            }
            KING => {
                for &(dr, dc) in &ORTH {
                    let nr = r + dr;
                    let nc = c + dc;
                    if !in_palace(side, nr, nc) {
                        continue;
                    }
                    let idx = (nr * 9 + nc) as usize;
                    let q = board[idx];
                    if q == 0 || side_of(q) != side {
                        output[count] = move_base | idx as i32;
                        count += 1;
                    }
                }
                let f = if side == RED { -1 } else { 1 };
                let mut nr = r + f;
                while (0..10).contains(&nr) {
                    let idx = (nr * 9 + c) as usize;
                    let q = board[idx];
                    if q != 0 {
                        if q == (-side * 11) as i8 {
                            output[count] = move_base | idx as i32;
                            count += 1;
                        }
                        break;
                    }
                    nr += f;
                }
            }
            PAWN => {
                let fwd = if side == RED { -1 } else { 1 };
                let pnr = r + fwd;
                if (0..10).contains(&pnr) {
                    let idx = (pnr * 9 + c) as usize;
                    let q = board[idx];
                    if q == 0 || side_of(q) != side {
                        output[count] = move_base | idx as i32;
                        count += 1;
                    }
                }
                let crossed = if side == RED { r <= 4 } else { r >= 5 };
                if crossed {
                    if c > 0 {
                        let idx = (r * 9 + c - 1) as usize;
                        let q = board[idx];
                        if q == 0 || side_of(q) != side {
                            output[count] = move_base | idx as i32;
                            count += 1;
                        }
                    }
                    if c < 8 {
                        let idx = (r * 9 + c + 1) as usize;
                        let q = board[idx];
                        if q == 0 || side_of(q) != side {
                            output[count] = move_base | idx as i32;
                            count += 1;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    count
}

#[inline]
pub fn find_general(board: &[i8], side: i32) -> Option<usize> {
    let target = (side * 11) as i8;
    board.iter().position(|&pc| pc == target)
}

pub fn is_attacked(board: &[i8], sq: usize, by_side: i32, mode: XiangqiMode) -> bool {
    let r = (sq / 9) as i32;
    let c = (sq % 9) as i32;
    let restricted_ae = mode == XiangqiMode::Normal;

    for &(dr, dc) in &ORTH {
        let mut nr = r + dr;
        let mut nc = c + dc;
        let mut first: Option<usize> = None;
        let mut second: Option<usize> = None;

        while (0..10).contains(&nr) && (0..9).contains(&nc) {
            let idx = (nr * 9 + nc) as usize;
            if board[idx] != 0 {
                if first.is_none() {
                    first = Some(idx);
                } else {
                    second = Some(idx);
                    break;
                }
            }
            nr += dr;
            nc += dc;
        }

        if let Some(fidx) = first {
            let q = board[fidx];
            if side_of(q) == by_side {
                let et = effective_type(board, fidx);
                let fr = (fidx / 9) as i32;
                let fc = (fidx % 9) as i32;
                let dist = (fr - r).abs() + (fc - c).abs();
                if et == ROOK {
                    return true;
                }
                if et == KING && (dist == 1 || dc == 0) {
                    return true;
                }
                if et == PAWN && dist == 1 {
                    if dc == 0 {
                        if fr + (if by_side == RED { -1 } else { 1 }) == r {
                            return true;
                        }
                    } else if dr == 0 && (if by_side == RED { fr <= 4 } else { fr >= 5 }) {
                        return true;
                    }
                }
            }
        }

        if let Some(sidx) = second {
            let q = board[sidx];
            if side_of(q) == by_side && effective_type(board, sidx) == CANNON {
                return true;
            }
        }
    }

    for &(dr, dc) in &KNIGHT {
        let hr = r + dr;
        let hc = c + dc;
        if !(0..10).contains(&hr) || !(0..9).contains(&hc) {
            continue;
        }
        let idx = (hr * 9 + hc) as usize;
        let q = board[idx];
        if q == 0 || side_of(q) != by_side || effective_type(board, idx) != HORSE {
            continue;
        }
        let (lr, lc) = if dr == 2 || dr == -2 {
            (hr - (dr / 2), hc)
        } else {
            (hr, hc - (dc / 2))
        };
        if board[(lr * 9 + lc) as usize] == 0 {
            return true;
        }
    }

    for &(dr, dc) in &DIAG {
        let nr = r + dr;
        let nc = c + dc;
        if !(0..10).contains(&nr) || !(0..9).contains(&nc) {
            continue;
        }
        let idx = (nr * 9 + nc) as usize;
        let q = board[idx];
        if q != 0 && side_of(q) == by_side && effective_type(board, idx) == ADVISOR {
            if (!restricted_ae && !is_hidden(q)) || in_palace(by_side, r, c) {
                return true;
            }
        }
    }

    for &(dr, dc) in &DIAG {
        let nr = r + dr * 2;
        let nc = c + dc * 2;
        if !(0..10).contains(&nr) || !(0..9).contains(&nc) {
            continue;
        }
        if board[((r + dr) * 9 + (c + dc)) as usize] != 0 {
            continue;
        }
        let idx = (nr * 9 + nc) as usize;
        let q = board[idx];
        if q != 0 && side_of(q) == by_side && effective_type(board, idx) == ELEPHANT {
            if !restricted_ae || in_own_half(by_side, r) {
                return true;
            }
        }
    }

    false
}

#[inline]
pub fn is_in_check(board: &[i8], side: i32, mode: XiangqiMode) -> bool {
    find_general(board, side).is_some_and(|g| is_attacked(board, g, -side, mode))
}

#[inline]
pub fn do_move(board: &mut [i8], truth: &mut [i8], mv: i32) -> MoveUndo {
    let from = move_from(mv);
    let to = move_to(mv);
    let pc = board[from];
    let cap = board[to];
    let mag = (pc as i32).abs();
    let ctrl = side_of(pc);
    let hidden = mag < 10;
    let tr = if hidden { truth[from] } else { 0 };
    let cap_tr = if cap != 0 { truth[to] } else { 0 };
    let mut true_side = ctrl;
    let mut true_type = if mag >= 10 {
        mag - 10
    } else {
        SLOT_TYPE[from] as i32
    };
    let mut new_pc = pc;

    if hidden {
        if tr != 0 {
            true_side = side_of(tr);
            true_type = (tr as i32).abs();
            new_pc = (true_side * (10 + true_type)) as i8;
        } else {
            new_pc = (ctrl * (10 + SLOT_TYPE[from] as i32)) as i8;
        }
        truth[from] = 0;
    }

    board[to] = new_pc;
    board[from] = 0;
    truth[to] = 0;

    MoveUndo {
        from,
        to,
        piece: pc,
        captured: cap,
        was_hidden: hidden,
        truth_from: tr,
        captured_truth: cap_tr,
        control_side: ctrl,
        true_side,
        true_type,
        converted: hidden && true_side != ctrl,
    }
}

#[inline]
pub fn undo_move(board: &mut [i8], truth: &mut [i8], undo: &MoveUndo) {
    board[undo.from] = undo.piece;
    board[undo.to] = undo.captured;
    if undo.was_hidden {
        truth[undo.from] = undo.truth_from;
    }
    if undo.captured != 0 {
        truth[undo.to] = undo.captured_truth;
    }
}

/// Strictly non-leaking zero-allocation legal move generator (never inspects hidden Truth).
pub fn get_legal_moves(board: &[i8], side: i32, mode: XiangqiMode) -> MoveList {
    let mut scratch = [0i8; 90];
    scratch.copy_from_slice(&board[..90]);

    let mut pseudo = [0i32; 128];
    let pseudo_count = generate_pseudo_legal_moves(&scratch, side, mode, &mut pseudo);
    let mut legal = MoveList::new();

    for &m in &pseudo[..pseudo_count] {
        let from = move_from(m);
        let to = move_to(m);
        let pc = scratch[from];
        let cap = scratch[to];

        if cap == (-side * 11) as i8 {
            legal.push(m);
            continue;
        }

        let mag = (pc as i32).abs();
        scratch[to] = if mag < 10 {
            (side * (10 + SLOT_TYPE[from] as i32)) as i8
        } else {
            pc
        };
        scratch[from] = 0;

        let ok = find_general(&scratch, side).is_some_and(|g| !is_attacked(&scratch, g, -side, mode));

        scratch[from] = pc;
        scratch[to] = cap;

        if ok {
            legal.push(m);
        }
    }
    legal
}

pub fn evaluate_post_move_status(board: &[i8], side_to_move: i32, mode: XiangqiMode) -> PostMoveStatus {
    let Some(g) = find_general(board, side_to_move) else {
        return PostMoveStatus {
            is_over: true,
            winner: -side_to_move,
            reason: "将帅被擒".into(),
            in_check: false,
            self_exposed: false,
        };
    };
    let Some(g_prev) = find_general(board, -side_to_move) else {
        return PostMoveStatus {
            is_over: true,
            winner: side_to_move,
            reason: "将帅被擒".into(),
            in_check: false,
            self_exposed: false,
        };
    };

    let chk = is_attacked(board, g, -side_to_move, mode);
    let self_exposed =
        mode == XiangqiMode::FullBlind && is_attacked(board, g_prev, side_to_move, mode);

    let moves = get_legal_moves(board, side_to_move, mode);
    if moves.is_empty() {
        return PostMoveStatus {
            is_over: true,
            winner: -side_to_move,
            reason: if chk { "绝杀" } else { "困毙" }.into(),
            in_check: chk,
            self_exposed,
        };
    }

    PostMoveStatus {
        is_over: false,
        winner: 0,
        reason: String::new(),
        in_check: chk,
        self_exposed,
    }
}

pub fn position_key(board: &[i8], side: i32, mode: XiangqiMode) -> String {
    let mut s = String::with_capacity(220);
    use std::fmt::Write;
    let _ = write!(&mut s, "{}|{}|", mode as i32, side);
    for (i, &b) in board.iter().take(90).enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(&mut s, "{b}");
    }
    s
}

pub fn apply_move_to_new_snapshot(
    prev: &XiangqiSnapshot,
    mv: i32,
    prior_history: Option<&[XiangqiSnapshot]>,
) -> XiangqiSnapshot {
    let mut next = prev.clone();
    let from = move_from(mv);
    let to = move_to(mv);
    let cap = next.board[to];
    let cap_hidden = cap != 0 && (cap as i32).abs() < 10;
    let slot_t = SLOT_TYPE[from] as i32;
    let cap_slot = if cap != 0 { SLOT_TYPE[to] as i32 } else { 0 };
    let cap_side = if cap != 0 { side_of(cap) } else { 0 };
    let cap_type = if cap != 0 {
        if cap_hidden {
            cap_slot
        } else {
            (cap as i32).abs() - 10
        }
    } else {
        0
    };

    let desc = describe_move(&prev.board, mv);
    let undo = do_move(&mut next.board, &mut next.truth, mv);

    if undo.was_hidden {
        if undo.true_side == RED {
            next.seen_red[undo.true_type as usize] += 1;
        } else {
            next.seen_black[undo.true_type as usize] += 1;
        }
    }

    next.side_to_move = -prev.side_to_move;
    let st = evaluate_post_move_status(&next.board, next.side_to_move, next.mode);
    let mut over = st.is_over;
    let mut winner = st.winner;
    let mut reason = st.reason;

    let no_progress = if cap_side != 0 || undo.was_hidden {
        0
    } else {
        prev.no_progress_plies + 1
    };
    if !over && no_progress >= 120 {
        over = true;
        winner = 0;
        reason = if prev.mode == XiangqiMode::Normal {
            "60 回合无吃子"
        } else {
            "60 回合无吃子无翻子"
        }
        .into();
    }

    if !over
        && let Some(hist) = prior_history
    {
        let rep_count = 1
            + hist
                .iter()
                .filter(|h| {
                    h.mode == next.mode
                        && h.side_to_move == next.side_to_move
                        && h.board == next.board
                })
                .count();
        if rep_count >= 3 {
            over = true;
            winner = 0;
            reason = "三次重复局面".into();
        }
    }

    next.last_move = Some(XiangqiMoveRecord {
        from: from as i32,
        to: to as i32,
        side: prev.side_to_move,
        was_hidden: undo.was_hidden,
        slot_type: slot_t,
        revealed_type: if undo.was_hidden { undo.true_type } else { 0 },
        revealed_side: if undo.was_hidden {
            undo.true_side
        } else {
            prev.side_to_move
        },
        converted: undo.converted,
        captured_side: cap_side,
        captured_hidden: cap_hidden,
        captured_slot: cap_slot,
        captured_type: cap_type,
        piece_name: desc.piece_name,
        chinese_notation: desc.chinese_notation,
        coord_notation: desc.coord_notation,
        captured_name: desc.captured_name,
    });

    next.is_over = over;
    next.winner = winner;
    next.reason = reason;
    next.in_check = st.in_check;
    next.self_exposed = st.self_exposed;
    next.no_progress_plies = no_progress;
    next
}

pub fn to_chinese_move(board: &[i8], mv: i32) -> String {
    let from = move_from(mv);
    let to = move_to(mv);
    let pc = board[from];
    if pc == 0 {
        return format!("{}→{}", coord_name(from), coord_name(to));
    }

    let side = side_of(pc);
    let mag = (pc as i32).abs();
    if mag < 10 {
        return format!(
            "暗{} {}→{}",
            piece_name(SLOT_TYPE[from] as i32, side),
            coord_name(from),
            coord_name(to)
        );
    }

    let typ = mag - 10;
    let fr = from / 9;
    let fc = from % 9;
    let tr = to / 9;
    let tc = to % 9;
    let name = piece_name(typ, side);
    let cols = if side == RED {
        &RED_FILE_LABELS
    } else {
        &BLACK_FILE_LABELS
    };

    let mut same_col = Vec::with_capacity(4);
    for rr in 0..10 {
        if board[rr * 9 + fc] == pc {
            same_col.push(rr);
        }
    }

    let prefix = if same_col.len() == 2 && !matches!(typ, KING | ADVISOR | ELEPHANT) {
        let other = if same_col[0] == fr {
            same_col[1]
        } else {
            same_col[0]
        };
        let is_front = if side == RED { fr < other } else { fr > other };
        format!("{}{name}", if is_front { "前" } else { "后" })
    } else if same_col.len() > 2 && typ == PAWN {
        if side == RED {
            same_col.sort();
        } else {
            same_col.sort_by(|a, b| b.cmp(a));
        }
        let rank_idx = same_col.iter().position(|&r| r == fr).unwrap_or(0) + 1;
        format!("{rank_idx}{name}")
    } else {
        format!("{name}{}", cols[fc])
    };

    let (action, target) = if fr == tr {
        ("平", cols[tc].to_string())
    } else {
        let forward = if side == RED { tr < fr } else { tr > fr };
        let act = if forward { "进" } else { "退" };
        let tgt = if matches!(typ, HORSE | ADVISOR | ELEPHANT) {
            cols[tc].to_string()
        } else {
            let diff = fr.abs_diff(tr);
            if side == RED {
                RED_STEP_LABELS[diff.clamp(1, 9)].to_string()
            } else {
                diff.to_string()
            }
        };
        (act, tgt)
    };

    format!("{prefix}{action}{target}")
}

pub fn describe_move(board: &[i8], mv: i32) -> MoveDescription {
    let from = move_from(mv);
    let to = move_to(mv);
    let pc = board[from];
    let cap = board[to];
    let side = side_of(pc);
    let mag = (pc as i32).abs();
    let hidden = mag < 10;
    let typ = if hidden {
        SLOT_TYPE[from] as i32
    } else {
        mag - 10
    };

    let piece_str = if hidden {
        format!("暗{}", piece_name(typ, side))
    } else {
        piece_name(typ, side).to_string()
    };
    let cn = to_chinese_move(board, mv);
    let coord = format!("{}→{}", coord_name(from), coord_name(to));

    if cap == 0 {
        return MoveDescription {
            from,
            to,
            side,
            is_hidden: hidden,
            piece_name: piece_str,
            chinese_notation: cn,
            coord_notation: coord,
            has_capture: false,
            captured_side: 0,
            captured_hidden: false,
            captured_name: String::new(),
        };
    }

    let cs = side_of(cap);
    let cm = (cap as i32).abs();
    let ch = cm < 10;
    let ct = if ch { SLOT_TYPE[to] as i32 } else { cm - 10 };
    let cap_name = if ch {
        format!("暗{}", piece_name(ct, cs))
    } else {
        piece_name(ct, cs).to_string()
    };
    MoveDescription {
        from,
        to,
        side,
        is_hidden: hidden,
        piece_name: piece_str,
        chinese_notation: cn,
        coord_notation: coord,
        has_capture: true,
        captured_side: cs,
        captured_hidden: ch,
        captured_name: cap_name,
    }
}

pub fn count_pieces(board: &[i8], side: i32) -> (i32, i32, i32) {
    let mut hidden = 0;
    let mut revealed = 0;
    for &pc in board.iter().take(90) {
        if pc != 0 && side_of(pc) == side {
            if (pc as i32).abs() < 10 {
                hidden += 1;
            } else {
                revealed += 1;
            }
        }
    }
    (hidden, revealed, hidden + revealed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn dark_advisor_first_move_stays_inside_palace_while_revealed_advisor_can_leave() {
        for mode in [XiangqiMode::SemiBlind, XiangqiMode::FullBlind] {
            let mut rng = StdRng::seed_from_u64(42);
            let snap = create_new_game(mode, &mut rng);

            // Red unflipped dark Advisors start at (9,3)=84 and (9,5)=86 -> ONLY (8,4)=76 is inside palace!
            let mut buf = [0i32; 128];
            let n_red = generate_pseudo_legal_moves(&snap.board, RED, mode, &mut buf);
            let red_d0_targets: Vec<usize> = buf[..n_red]
                .iter()
                .filter(|&&mv| move_from(mv) == 84)
                .map(|&mv| move_to(mv))
                .collect();
            let red_f0_targets: Vec<usize> = buf[..n_red]
                .iter()
                .filter(|&&mv| move_from(mv) == 86)
                .map(|&mv| move_to(mv))
                .collect();
            assert_eq!(red_d0_targets, vec![76], "{mode:?}: Red left dark Advisor must only move to (8,4)");
            assert_eq!(red_f0_targets, vec![76], "{mode:?}: Red right dark Advisor must only move to (8,4)");
            assert!(!is_attacked(&snap.board, 74, RED, mode), "{mode:?}: dark Advisor must not attack (8,2) outside palace");
            assert!(is_attacked(&snap.board, 76, RED, mode), "{mode:?}: dark Advisor must attack (8,4) inside palace");

            // Black unflipped dark Advisors start at (0,3)=3 and (0,5)=5 -> ONLY (1,4)=13 is inside palace!
            let n_blk = generate_pseudo_legal_moves(&snap.board, BLACK, mode, &mut buf);
            let blk_d9_targets: Vec<usize> = buf[..n_blk]
                .iter()
                .filter(|&&mv| move_from(mv) == 3)
                .map(|&mv| move_to(mv))
                .collect();
            let blk_f9_targets: Vec<usize> = buf[..n_blk]
                .iter()
                .filter(|&&mv| move_from(mv) == 5)
                .map(|&mv| move_to(mv))
                .collect();
            assert_eq!(blk_d9_targets, vec![13], "{mode:?}: Black left dark Advisor must only move to (1,4)");
            assert_eq!(blk_f9_targets, vec![13], "{mode:?}: Black right dark Advisor must only move to (1,4)");
            assert!(!is_attacked(&snap.board, 11, BLACK, mode), "{mode:?}: dark Advisor must not attack (1,2) outside palace");

            // Once flipped into a revealed Advisor (10 + ADVISOR = 12), it CAN leave the Nine-Palace in blind modes!
            let mut board = snap.board;
            board[84] = (RED * (10 + ADVISOR)) as i8;
            let n_rev = generate_pseudo_legal_moves(&board, RED, mode, &mut buf);
            let rev_targets: Vec<usize> = buf[..n_rev]
                .iter()
                .filter(|&&mv| move_from(mv) == 84)
                .map(|&mv| move_to(mv))
                .collect();
            assert!(rev_targets.contains(&74), "{mode:?}: revealed Advisor should be able to leave palace to (8,2)");
            assert!(rev_targets.contains(&76), "{mode:?}: revealed Advisor should still move inside palace to (8,4)");
        }

        // In Normal mode, even revealed Advisor stays strictly inside the Nine-Palace.
        let mut rng = StdRng::seed_from_u64(7);
        let normal = create_new_game(XiangqiMode::Normal, &mut rng);
        let mut buf = [0i32; 128];
        let n_norm = generate_pseudo_legal_moves(&normal.board, RED, XiangqiMode::Normal, &mut buf);
        let norm_targets: Vec<usize> = buf[..n_norm]
            .iter()
            .filter(|&&mv| move_from(mv) == 84)
            .map(|&mv| move_to(mv))
            .collect();
        assert_eq!(norm_targets, vec![76]);
    }
}
