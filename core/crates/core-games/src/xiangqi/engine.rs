use std::collections::HashMap;
use std::time::{Duration, Instant};

use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use crate::CancelToken;

use super::models::{
    CandidateMove, GameAnalysisSummary, MoveGrade, MoveGradeResult, PvStep, XiangqiMode,
    XiangqiMoveRecord, XiangqiSnapshot, XiangqiThinkOptions, XiangqiThinkResult, consts::*,
};
use super::rules::{
    SLOT_TYPE, coord_name, describe_move, do_move, effective_type, find_general,
    generate_pseudo_legal_moves, get_legal_moves, get_tier, is_attacked, is_in_check, move_from,
    move_to, piece_name, shuffle_slice, side_of, undo_move,
};

const TT_BITS: usize = 16;
const TT_SIZE: usize = 1 << TT_BITS;
const TT_MASK: usize = TT_SIZE - 1;
const TT_EXACT: u8 = 1;
const TT_LOWER: u8 = 2;
const TT_UPPER: u8 = 3;
const PV_MAX: usize = 24;

// Red-perspective Piece-Square Tables (exact 1:1 copy from Homealo XiangqiEngine.cs)
const PST_PAWN: [i32; 90] = [
    9, 9, 9, 11, 13, 11, 9, 9, 9,
    19, 24, 34, 42, 44, 42, 34, 24, 19,
    19, 24, 32, 37, 37, 37, 32, 24, 19,
    19, 23, 27, 29, 30, 29, 27, 23, 19,
    14, 18, 20, 27, 29, 27, 20, 18, 14,
    7, 0, 13, 0, 16, 0, 13, 0, 7,
    7, 0, 7, 0, 15, 0, 7, 0, 7,
    0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0,
];

const PST_PAWN_BONUS: [i32; 90] = [
    90, 95, 105, 115, 120, 115, 105, 95, 90,
    90, 100, 110, 125, 130, 125, 110, 100, 90,
    70, 82, 95, 110, 115, 110, 95, 82, 70,
    55, 65, 78, 90, 95, 90, 78, 65, 55,
    40, 48, 56, 65, 70, 65, 56, 48, 40,
    0, 0, 6, 0, 12, 0, 6, 0, 0,
    0, 0, 0, 0, 8, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0,
];

const PST_ROOK: [i32; 90] = [
    14, 14, 12, 18, 16, 18, 12, 14, 14,
    16, 20, 18, 24, 26, 24, 18, 20, 16,
    12, 12, 12, 18, 18, 18, 12, 12, 12,
    12, 18, 16, 22, 22, 22, 16, 18, 12,
    12, 14, 12, 18, 18, 18, 12, 14, 12,
    12, 16, 14, 20, 20, 20, 14, 16, 12,
    6, 10, 8, 14, 14, 14, 8, 10, 6,
    4, 8, 6, 14, 12, 14, 6, 8, 4,
    8, 4, 8, 16, 8, 16, 8, 4, 8,
    -2, 10, 6, 14, 12, 14, 6, 10, -2,
];

const PST_HORSE: [i32; 90] = [
    4, 8, 16, 12, 4, 12, 16, 8, 4,
    4, 10, 28, 16, 8, 16, 28, 10, 4,
    12, 14, 16, 20, 18, 20, 16, 14, 12,
    8, 24, 18, 24, 20, 24, 18, 24, 8,
    6, 16, 14, 18, 16, 18, 14, 16, 6,
    4, 12, 16, 14, 12, 14, 16, 12, 4,
    2, 6, 8, 6, 10, 6, 8, 6, 2,
    4, 2, 8, 8, 4, 8, 8, 2, 4,
    0, 2, 4, 4, -2, 4, 4, 2, 0,
    0, -4, 0, 0, 0, 0, 0, -4, 0,
];

const PST_CANNON: [i32; 90] = [
    6, 4, 0, -10, -12, -10, 0, 4, 6,
    2, 2, 0, -4, -14, -4, 0, 2, 2,
    2, 2, 0, -10, -8, -10, 0, 2, 2,
    0, 0, -2, 4, 10, 4, -2, 0, 0,
    0, 0, 0, 2, 8, 2, 0, 0, 0,
    -2, 0, 4, 2, 6, 2, 4, 0, -2,
    0, 0, 0, 2, 4, 2, 0, 0, 0,
    4, 0, 8, 6, 10, 6, 8, 0, 4,
    0, 2, 4, 6, 6, 6, 4, 2, 0,
    0, 0, 2, 6, 6, 6, 2, 0, 0,
];

const ZOBRIST_TABLE: ([u64; 35 * 90], u64) = build_zobrist();

const fn splitmix64(x: &mut u64) -> u64 {
    *x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const fn build_zobrist() -> ([u64; 35 * 90], u64) {
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let mut piece = [0u64; 35 * 90];
    let mut i = 0;
    while i < 35 * 90 {
        piece[i] = splitmix64(&mut state);
        i += 1;
    }
    let side = splitmix64(&mut state);
    (piece, side)
}

#[inline]
pub fn compute_zobrist_hash(board: &[i8], side: i32) -> u64 {
    let (ref zp, zs) = ZOBRIST_TABLE;
    let mut h = 0u64;
    for (s, &pc) in board.iter().take(90).enumerate() {
        if pc != 0 {
            h ^= zp[((pc as i32 + 17) as usize) * 90 + s];
        }
    }
    if side == BLACK {
        h ^= zs;
    }
    h
}

#[inline]
pub fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

pub fn format_advantage_text(red_cp: f64) -> String {
    if red_cp.abs() > (MATE_SCORE - 200) as f64 {
        return if red_cp > 0.0 {
            "红方绝杀".into()
        } else {
            "黑方绝杀".into()
        };
    }
    let pawns = red_cp / 120.0;
    if pawns.abs() < 0.35 {
        return "均势".into();
    }
    if pawns > 0.0 {
        format!("红优 +{:.1} 兵", pawns.abs())
    } else {
        format!("黑优 +{:.1} 兵", pawns.abs())
    }
}

pub fn build_sampled_world<R: Rng + ?Sized>(
    public_board: &[i8],
    seen_red: &[i32; 8],
    seen_black: &[i32; 8],
    mode: XiangqiMode,
    rng: &mut R,
) -> ([i8; 90], [i8; 90]) {
    let mut b = [0i8; 90];
    b.copy_from_slice(&public_board[..90]);
    let mut t = [0i8; 90];
    if mode == XiangqiMode::Normal {
        return (b, t);
    }

    if mode == XiangqiMode::SemiBlind {
        let mut pool = [0i8; 15];
        let mut hidden_sq = [0usize; 15];
        for sd in [RED, BLACK] {
            let sc = if sd == RED { seen_red } else { seen_black };
            let mut pool_count = 0usize;
            for ty in 2..=7 {
                let n = (INITIAL_COUNTS[ty] - sc[ty]).max(0);
                for _ in 0..n {
                    if pool_count < 15 {
                        pool[pool_count] = (sd * ty as i32) as i8;
                        pool_count += 1;
                    }
                }
            }
            let mut hidden_count = 0usize;
            for (s, &pc) in b.iter().enumerate() {
                if pc != 0 && side_of(pc) == sd && (pc as i32).abs() < 10 && hidden_count < 15 {
                    hidden_sq[hidden_count] = s;
                    hidden_count += 1;
                }
            }
            shuffle_slice(&mut pool[..pool_count], rng);
            for h in 0..hidden_count {
                t[hidden_sq[h]] = if h < pool_count {
                    pool[h]
                } else {
                    (sd * SLOT_TYPE[hidden_sq[h]] as i32) as i8
                };
            }
        }
    } else {
        let mut pool = [0i8; 30];
        let mut pool_count = 0usize;
        for ty in 2..=7 {
            let nr = (INITIAL_COUNTS[ty] - seen_red[ty]).max(0);
            for _ in 0..nr {
                if pool_count < 30 {
                    pool[pool_count] = ty as i8;
                    pool_count += 1;
                }
            }
            let nb = (INITIAL_COUNTS[ty] - seen_black[ty]).max(0);
            for _ in 0..nb {
                if pool_count < 30 {
                    pool[pool_count] = -(ty as i8);
                    pool_count += 1;
                }
            }
        }
        let mut hidden_sq = [0usize; 30];
        let mut hidden_count = 0usize;
        for (s, &pc) in b.iter().enumerate() {
            if pc != 0 && (pc as i32).abs() < 10 && hidden_count < 30 {
                hidden_sq[hidden_count] = s;
                hidden_count += 1;
            }
        }
        shuffle_slice(&mut pool[..pool_count], rng);
        for k in 0..hidden_count {
            t[hidden_sq[k]] = if k < pool_count {
                pool[k]
            } else {
                (side_of(b[hidden_sq[k]]) * SLOT_TYPE[hidden_sq[k]] as i32) as i8
            };
        }
    }

    (b, t)
}

pub fn evaluate(board: &[i8], truth: &[i8], mode: XiangqiMode) -> i32 {
    let mut sc = 0i32;
    let (mut r_rooks, mut b_rooks, mut r_cannons, mut b_cannons, mut r_horses, mut b_horses) =
        (0, 0, 0, 0, 0, 0);

    for s in 0..90 {
        let pc = board[s];
        if pc == 0 {
            continue;
        }
        let ctrl = side_of(pc);
        let mag = (pc as i32).abs();
        let mut sd = ctrl;
        let typ: i32;

        if mag >= 10 {
            typ = mag - 10;
        } else {
            let tr = truth[s];
            if tr != 0 {
                sd = side_of(tr);
                typ = (tr as i32).abs();
            } else {
                typ = SLOT_TYPE[s] as i32;
            }
            if mode == XiangqiMode::FullBlind {
                let st = SLOT_TYPE[s] as i32;
                sc += ctrl
                    * match st {
                        ROOK => 34,
                        CANNON => 26,
                        HORSE => 20,
                        _ => 8,
                    };
            }
        }

        let pst_idx = if sd == RED { s } else { 89 - s };
        let mut v = PIECE_VALUES[typ as usize];
        match typ {
            PAWN => {
                v += (PST_PAWN[pst_idx] * 4 / 5) + PST_PAWN_BONUS[pst_idx];
            }
            ROOK => {
                v += PST_ROOK[pst_idx];
                if sd == RED {
                    r_rooks += 1;
                } else {
                    b_rooks += 1;
                }
            }
            HORSE => {
                v += PST_HORSE[pst_idx];
                if sd == RED {
                    r_horses += 1;
                } else {
                    b_horses += 1;
                }
            }
            CANNON => {
                v += PST_CANNON[pst_idx];
                if sd == RED {
                    r_cannons += 1;
                } else {
                    b_cannons += 1;
                }
            }
            ADVISOR | ELEPHANT => {
                if mode != XiangqiMode::Normal {
                    let r = (s / 9) as i32;
                    v += 28 + if sd == RED { 9 - r } else { r } * 3;
                } else {
                    let c = (s % 9) as i32;
                    v += (4 - (c - 4).abs()) * 3;
                }
            }
            KING => {
                let kr = s / 9;
                let kc = s % 9;
                if kc == 4 && (kr == 0 || kr == 9) {
                    v += 8;
                }
            }
            _ => {}
        }
        sc += sd * v;
    }

    if r_rooks >= 2 {
        sc += 28;
    }
    if b_rooks >= 2 {
        sc -= 28;
    }
    if r_rooks > 0 && r_horses > 0 && r_cannons > 0 {
        sc += 14;
    }
    if b_rooks > 0 && b_horses > 0 && b_cannons > 0 {
        sc -= 14;
    }
    sc
}

#[derive(Clone, Copy, Default)]
struct TtEntry {
    key: u64,
    score: i32,
    mv: i32,
    depth: i8,
    flag: u8,
}

struct SearchContext<'a> {
    mode: XiangqiMode,
    use_tt: bool,
    deadline: Instant,
    cancel: &'a CancelToken,
    q_depth: i32,
    max_ext_ply: i32,
    tt: Vec<TtEntry>,
    killer0: [i32; 64],
    killer1: [i32; 64],
    history: Vec<i32>,
    pv_table: [[i32; PV_MAX]; PV_MAX],
    pv_len: [usize; PV_MAX],
    nodes: u64,
    aborted: bool,
}

impl<'a> SearchContext<'a> {
    fn new(
        mode: XiangqiMode,
        use_tt: bool,
        time_ms: u64,
        max_depth: i32,
        cancel: &'a CancelToken,
    ) -> Self {
        Self {
            mode,
            use_tt,
            deadline: Instant::now() + Duration::from_millis(time_ms),
            cancel,
            q_depth: if max_depth >= 5 {
                4
            } else if max_depth >= 3 {
                3
            } else {
                2
            },
            max_ext_ply: max_depth + 4,
            tt: if use_tt {
                vec![TtEntry::default(); TT_SIZE]
            } else {
                Vec::new()
            },
            killer0: [-1; 64],
            killer1: [-1; 64],
            history: vec![0; 128 * 90],
            pv_table: [[0; PV_MAX]; PV_MAX],
            pv_len: [0; PV_MAX],
            nodes: 0,
            aborted: false,
        }
    }

    #[inline]
    fn check_abort(&mut self) -> bool {
        self.nodes += 1;
        if (self.nodes & 511) == 0
            && (self.cancel.is_cancelled() || Instant::now() >= self.deadline)
        {
            self.aborted = true;
        }
        self.aborted
    }
}

#[derive(Default)]
struct RootSearchResult {
    move_scores: Vec<(i32, i32)>,
    best_move: i32,
    depth: i32,
    nodes: u64,
    pv_moves: Vec<i32>,
}

#[inline]
fn capture_value(board: &[i8], mv: i32) -> i32 {
    let from = move_from(mv);
    let to = move_to(mv);
    let ct = effective_type(board, to) as usize;
    let at = effective_type(board, from) as usize;
    PIECE_VALUES[ct] * 16 - PIECE_VALUES[at]
}

#[inline]
fn store_tt(tt: &mut [TtEntry], hash: u64, depth: i32, mut score: i32, flag: u8, mv: i32, ply: i32) {
    let slot = &mut tt[(hash as usize) & TT_MASK];
    if slot.flag != 0 && slot.key == hash && (slot.depth as i32) > depth {
        return;
    }
    if score > MATE_SCORE - 100 {
        score += ply;
    } else if score < -MATE_SCORE + 100 {
        score -= ply;
    }
    *slot = TtEntry {
        key: hash,
        score,
        mv,
        depth: depth as i8,
        flag,
    };
}

#[inline]
fn read_tt_score(raw: i32, ply: i32) -> i32 {
    if raw > MATE_SCORE - 100 {
        raw - ply
    } else if raw < -MATE_SCORE + 100 {
        raw + ply
    } else {
        raw
    }
}

fn search_root(
    b: &mut [i8; 90],
    t: &mut [i8; 90],
    side: i32,
    mode: XiangqiMode,
    time_ms: u64,
    max_depth: i32,
    cancel: &CancelToken,
) -> RootSearchResult {
    let use_tt = mode == XiangqiMode::Normal;
    let mut ctx = SearchContext::new(mode, use_tt, time_ms, max_depth, cancel);
    let mut moves = get_legal_moves(b, side, mode);
    if moves.is_empty() {
        return RootSearchResult {
            best_move: -1,
            ..Default::default()
        };
    }

    moves.sort_by(|&x, &y| {
        let bx = if b[move_to(x)] != 0 {
            100_000 + capture_value(b, x)
        } else {
            0
        };
        let by = if b[move_to(y)] != 0 {
            100_000 + capture_value(b, y)
        } else {
            0
        };
        by.cmp(&bx)
    });

    let h0 = compute_zobrist_hash(b, side);
    let (ref zp, zs) = ZOBRIST_TABLE;
    let mut prev_scores: Option<HashMap<i32, i32>> = None;
    let mut best_depth = 0;
    let mut best_pv: Vec<i32> = Vec::new();

    for d in 1..=max_depth {
        if d > 1
            && let Some(ref ps) = prev_scores
        {
            moves.sort_by(|&x, &y| {
                let sx = ps.get(&x).copied().unwrap_or(-MATE_SCORE);
                let sy = ps.get(&y).copied().unwrap_or(-MATE_SCORE);
                sy.cmp(&sx)
            });
        }

        ctx.aborted = false;
        let mut cur_scores = HashMap::with_capacity(moves.len());
        let mut best_sc = -MATE_SCORE;
        let mut best_m = -1;
        let mut iter_pv: Vec<i32> = Vec::new();

        for &m in &moves {
            let from = move_from(m);
            let to = move_to(m);
            let old_from = b[from];
            let old_to = b[to];
            let u = do_move(b, t, m);

            ctx.pv_len[1] = 1;
            let sc = if u.captured == (-side * 11) as i8 {
                MATE_SCORE - 1
            } else {
                let mut nh = h0
                    ^ zp[((old_from as i32 + 17) as usize) * 90 + from]
                    ^ zp[((b[to] as i32 + 17) as usize) * 90 + to]
                    ^ zs;
                if old_to != 0 {
                    nh ^= zp[((old_to as i32 + 17) as usize) * 90 + to];
                }
                -negamax(b, t, -side, d - 1, -MATE_SCORE, MATE_SCORE, 1, nh, &mut ctx)
            };

            undo_move(b, t, &u);
            if ctx.aborted {
                break;
            }

            cur_scores.insert(m, sc);
            if sc > best_sc {
                best_sc = sc;
                best_m = m;
                let rlen = if sc < MATE_SCORE - 1 {
                    ctx.pv_len[1].min(6).max(1)
                } else {
                    1
                };
                iter_pv.clear();
                iter_pv.push(m);
                for pi in 1..rlen {
                    iter_pv.push(ctx.pv_table[1][pi]);
                }
            }
        }

        if ctx.aborted || cur_scores.is_empty() {
            break;
        }

        prev_scores = Some(cur_scores);
        best_depth = d;
        if !iter_pv.is_empty() {
            best_pv = iter_pv;
        }
        if use_tt && best_m >= 0 {
            store_tt(&mut ctx.tt, h0, d, best_sc, TT_EXACT, best_m, 0);
        }
        if best_sc >= MATE_SCORE - 50 || Instant::now() >= ctx.deadline {
            break;
        }
    }

    let final_scores = prev_scores.unwrap_or_else(|| {
        let mut map = HashMap::with_capacity(moves.len());
        for &m in &moves {
            let u = do_move(b, t, m);
            let sc = if u.captured == (-side * 11) as i8 {
                MATE_SCORE - 1
            } else {
                side * evaluate(b, t, mode)
            };
            undo_move(b, t, &u);
            map.insert(m, sc);
        }
        best_depth = 1;
        map
    });

    let mut result_arr = Vec::with_capacity(final_scores.len());
    let mut final_best_m = -1;
    let mut final_best_sc = -MATE_SCORE;
    for &m in &moves {
        if let Some(&sc) = final_scores.get(&m) {
            result_arr.push((m, sc));
            if sc > final_best_sc {
                final_best_sc = sc;
                final_best_m = m;
            }
        }
    }

    RootSearchResult {
        move_scores: result_arr,
        best_move: final_best_m,
        depth: best_depth,
        nodes: ctx.nodes,
        pv_moves: best_pv,
    }
}

#[allow(clippy::too_many_arguments)]
fn negamax(
    b: &mut [i8; 90],
    t: &mut [i8; 90],
    side: i32,
    mut depth: i32,
    mut alpha: i32,
    mut beta: i32,
    ply: i32,
    hash: u64,
    ctx: &mut SearchContext<'_>,
) -> i32 {
    if ctx.check_abort() {
        return 0;
    }
    let ply_u = ply as usize;
    if ply_u < PV_MAX {
        ctx.pv_len[ply_u] = ply_u;
    }

    let orig_alpha = alpha;
    let use_tt = ctx.use_tt && ply > 0;
    let mut tt_best = -1;

    if use_tt {
        let entry = ctx.tt[(hash as usize) & TT_MASK];
        if entry.flag != 0 && entry.key == hash {
            tt_best = entry.mv;
            if (entry.depth as i32) >= depth {
                let ts = read_tt_score(entry.score, ply);
                if entry.flag == TT_EXACT {
                    return ts;
                }
                if entry.flag == TT_LOWER && ts > alpha {
                    alpha = ts;
                } else if entry.flag == TT_UPPER && ts < beta {
                    beta = ts;
                }
                if alpha >= beta {
                    return ts;
                }
            }
        }
    }

    let in_chk = is_in_check(b, side, ctx.mode);
    if in_chk && ply < ctx.max_ext_ply {
        depth += 1;
    }
    if depth <= 0 {
        return quiesce(b, t, side, alpha, beta, ply, ctx.q_depth, ctx);
    }

    let mut pseudo = [0i32; 128];
    let pseudo_count = generate_pseudo_legal_moves(b, side, ctx.mode, &mut pseudo);
    let mut order_scores = [0i32; 128];

    let k0 = if ply_u < 64 { ctx.killer0[ply_u] } else { -1 };
    let k1 = if ply_u < 64 { ctx.killer1[ply_u] } else { -1 };
    for i in 0..pseudo_count {
        let m = pseudo[i];
        let to = move_to(m);
        order_scores[i] = if m == tt_best {
            2_000_000
        } else if b[to] != 0 {
            1_000_000 + capture_value(b, m)
        } else if m == k0 {
            900_000
        } else if m == k1 {
            800_000
        } else {
            ctx.history.get(m as usize).copied().unwrap_or(0)
        };
    }

    let (ref zp, zs) = ZOBRIST_TABLE;
    let mut best = -MATE_SCORE;
    let mut best_move = -1;
    let mut legal = 0;

    for i in 0..pseudo_count {
        let mut best_idx = i;
        let mut top_sc = order_scores[i];
        for j in (i + 1)..pseudo_count {
            if order_scores[j] > top_sc {
                top_sc = order_scores[j];
                best_idx = j;
            }
        }
        if best_idx != i {
            pseudo.swap(i, best_idx);
            order_scores.swap(i, best_idx);
        }

        let mm = pseudo[i];
        let from = move_from(mm);
        let to = move_to(mm);
        let old_from = b[from];
        let old_to = b[to];
        let u = do_move(b, t, mm);

        if u.captured == (-side * 11) as i8 {
            undo_move(b, t, &u);
            return MATE_SCORE - ply;
        }

        let Some(g) = find_general(b, side) else {
            undo_move(b, t, &u);
            continue;
        };

        if u.converted && ctx.mode == XiangqiMode::FullBlind {
            let real_new = b[to];
            b[to] = (side * (10 + u.true_type)) as i8;
            let illegal_before_flip = is_attacked(b, g, -side, ctx.mode);
            b[to] = real_new;
            if illegal_before_flip {
                undo_move(b, t, &u);
                continue;
            }
        } else if is_attacked(b, g, -side, ctx.mode) {
            undo_move(b, t, &u);
            continue;
        }

        legal += 1;
        let mut nh = hash
            ^ zp[((old_from as i32 + 17) as usize) * 90 + from]
            ^ zp[((b[to] as i32 + 17) as usize) * 90 + to]
            ^ zs;
        if old_to != 0 {
            nh ^= zp[((old_to as i32 + 17) as usize) * 90 + to];
        }

        let sc = if legal == 1 {
            -negamax(b, t, -side, depth - 1, -beta, -alpha, ply + 1, nh, ctx)
        } else {
            let reduce = if ctx.mode == XiangqiMode::Normal
                && depth >= 3
                && legal >= 6
                && old_to == 0
                && !in_chk
            {
                1
            } else {
                0
            };
            let mut s = -negamax(
                b,
                t,
                -side,
                depth - 1 - reduce,
                -alpha - 1,
                -alpha,
                ply + 1,
                nh,
                ctx,
            );
            if !ctx.aborted && s > alpha && (reduce > 0 || s < beta) {
                s = -negamax(b, t, -side, depth - 1, -beta, -alpha, ply + 1, nh, ctx);
            }
            s
        };

        undo_move(b, t, &u);
        if ctx.aborted {
            return 0;
        }

        if sc > best {
            best = sc;
            best_move = mm;
        }
        if sc > alpha {
            alpha = sc;
            if ply_u + 1 < PV_MAX {
                ctx.pv_table[ply_u][ply_u] = mm;
                let nl = ctx.pv_len[ply_u + 1].min(PV_MAX);
                for pi in (ply_u + 1)..nl {
                    ctx.pv_table[ply_u][pi] = ctx.pv_table[ply_u + 1][pi];
                }
                ctx.pv_len[ply_u] = nl;
            }
            if alpha >= beta {
                if u.captured == 0 && ply_u < 64 {
                    if ctx.killer0[ply_u] != mm {
                        ctx.killer1[ply_u] = ctx.killer0[ply_u];
                        ctx.killer0[ply_u] = mm;
                    }
                    if let Some(h) = ctx.history.get_mut(mm as usize) {
                        *h += depth * depth;
                    }
                }
                if use_tt {
                    store_tt(&mut ctx.tt, hash, depth, beta, TT_LOWER, mm, ply);
                }
                return beta;
            }
        }
    }

    if legal == 0 {
        return -MATE_SCORE + ply;
    }
    if use_tt {
        store_tt(
            &mut ctx.tt,
            hash,
            depth,
            best,
            if best <= orig_alpha { TT_UPPER } else { TT_EXACT },
            best_move,
            ply,
        );
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn quiesce(
    b: &mut [i8; 90],
    t: &mut [i8; 90],
    side: i32,
    mut alpha: i32,
    beta: i32,
    ply: i32,
    q_depth: i32,
    ctx: &mut SearchContext<'_>,
) -> i32 {
    if ctx.check_abort() {
        return alpha;
    }

    let stand = side * evaluate(b, t, ctx.mode);
    if stand >= beta {
        return beta;
    }
    if stand > alpha {
        alpha = stand;
    }
    if q_depth <= 0 {
        return alpha;
    }

    let mut pseudo = [0i32; 128];
    let pseudo_count = generate_pseudo_legal_moves(b, side, ctx.mode, &mut pseudo);
    let mut caps = [0i32; 64];
    let mut cap_scores = [0i32; 64];
    let mut cap_count = 0usize;

    for &m in &pseudo[..pseudo_count] {
        let to = move_to(m);
        if b[to] == 0 {
            continue;
        }
        if b[to] == (-side * 11) as i8 {
            return MATE_SCORE - ply;
        }
        if cap_count < caps.len() {
            caps[cap_count] = m;
            cap_scores[cap_count] = capture_value(b, m);
            cap_count += 1;
        }
    }

    for i in 0..cap_count {
        let mut best_idx = i;
        let mut top = cap_scores[i];
        for j in (i + 1)..cap_count {
            if cap_scores[j] > top {
                top = cap_scores[j];
                best_idx = j;
            }
        }
        if best_idx != i {
            caps.swap(i, best_idx);
            cap_scores.swap(i, best_idx);
        }

        let u = do_move(b, t, caps[i]);
        if u.captured == (-side * 11) as i8 {
            undo_move(b, t, &u);
            return MATE_SCORE - ply;
        }
        if !(u.was_hidden && ctx.mode == XiangqiMode::FullBlind && u.converted) {
            let illegal = find_general(b, side).is_none_or(|g| is_attacked(b, g, -side, ctx.mode));
            if illegal {
                undo_move(b, t, &u);
                continue;
            }
        }

        let sc = -quiesce(b, t, -side, -beta, -alpha, ply + 1, q_depth - 1, ctx);
        undo_move(b, t, &u);
        if ctx.aborted {
            return alpha;
        }
        if sc >= beta {
            return beta;
        }
        if sc > alpha {
            alpha = sc;
        }
    }

    alpha
}

fn build_spoiler_safe_pv(
    snapshot: &XiangqiSnapshot,
    best_move: i32,
    normal_pv_moves: &[i32],
    max_plies: usize,
    rng: &mut StdRng,
    cancel: &CancelToken,
) -> Vec<PvStep> {
    let mut pv = Vec::with_capacity(max_plies);
    if snapshot.mode == XiangqiMode::Normal && !normal_pv_moves.is_empty() {
        let mut wb = [0i8; 90];
        wb.copy_from_slice(&snapshot.board[..90]);
        let mut wt = [0i8; 90];
        let mut cs = snapshot.side_to_move;
        for &pm in normal_pv_moves.iter().take(max_plies) {
            let pf = move_from(pm);
            let pt = move_to(pm);
            let pcap = wb[pt];
            let desc = describe_move(&wb, pm);
            do_move(&mut wb, &mut wt, pm);
            let cap_label = if pcap != 0 {
                piece_name((pcap as i32).abs() - 10, side_of(pcap)).to_string()
            } else {
                String::new()
            };
            pv.push(PvStep {
                side: cs,
                from: pf as i32,
                to: pt as i32,
                label: desc.chinese_notation,
                coord: desc.coord_notation,
                capture_label: cap_label,
                is_check: is_in_check(&wb, -cs, snapshot.mode),
            });
            cs = -cs;
            if find_general(&wb, cs).is_none() {
                break;
            }
        }
        return pv;
    }

    // Blind modes: strictly mask hidden flip outcomes so PV NEVER leaks secret truth!
    let (mut bw, mut bt) = build_sampled_world(
        &snapshot.board,
        &snapshot.seen_red,
        &snapshot.seen_black,
        snapshot.mode,
        rng,
    );
    let mut pub_state = [0u8; 90]; // 0 empty, 1 revealed, 2 hidden, 3 flipped-during-PV
    let mut pub_type = [0i32; 90];
    for sq in 0..90 {
        let pc = snapshot.board[sq];
        if pc == 0 {
            continue;
        }
        let mag = (pc as i32).abs();
        if mag >= 10 {
            pub_state[sq] = 1;
            pub_type[sq] = mag - 10;
        } else {
            pub_state[sq] = 2;
        }
    }

    let mut cs = snapshot.side_to_move;
    for p2 in 0..max_plies {
        if cancel.is_cancelled() {
            break;
        }
        let mm = if p2 == 0 {
            best_move
        } else {
            search_root(&mut bw, &mut bt, cs, snapshot.mode, 60, 2, cancel).best_move
        };
        if mm < 0 {
            break;
        }
        let ff = move_from(mm);
        let tt = move_to(mm);
        let is_h = pub_state[ff] == 2;
        let is_pv_rev = pub_state[ff] == 3;
        let label = if is_h {
            format!("暗{}", piece_name(SLOT_TYPE[ff] as i32, cs))
        } else if is_pv_rev {
            "已翻子".into()
        } else {
            piece_name(pub_type[ff], cs).to_string()
        };

        let mut cap_label = String::new();
        if bw[tt] != 0 {
            let cap_side = side_of(bw[tt]);
            if pub_state[tt] == 2 {
                cap_label = format!("暗{}", piece_name(SLOT_TYPE[tt] as i32, cap_side));
            } else if pub_state[tt] == 3 {
                cap_label = "已翻子".into();
            } else if pub_type[tt] > 0 {
                cap_label = piece_name(pub_type[tt], cap_side).to_string();
            }
        }

        do_move(&mut bw, &mut bt, mm);
        pub_state[ff] = 0;
        pub_type[ff] = 0;
        if is_h || is_pv_rev {
            pub_state[tt] = 3;
            pub_type[tt] = 0;
        } else {
            pub_state[tt] = 1;
            pub_type[tt] = (bw[tt] as i32).abs() - 10;
        }

        pv.push(PvStep {
            side: cs,
            from: ff as i32,
            to: tt as i32,
            label,
            coord: format!("{}→{}", coord_name(ff), coord_name(tt)),
            capture_label: cap_label,
            is_check: is_in_check(&bw, -cs, snapshot.mode),
        });

        cs = -cs;
        if find_general(&bw, cs).is_none() {
            break;
        }
    }

    pv
}

/// Parallel PIMC + Negamax/PVS/TT search with atomic cancellation.
pub fn think(
    snapshot: &XiangqiSnapshot,
    options: &XiangqiThinkOptions,
    cancel: &CancelToken,
) -> XiangqiThinkResult {
    let mode = snapshot.mode;
    let side = snapshot.side_to_move;
    let start = Instant::now();

    let tier = get_tier(options.level);
    let max_depth = options.max_depth.unwrap_or(tier.depth);
    let time_total = options.time_ms.unwrap_or(tier.time_ms);
    let samples = if mode == XiangqiMode::Normal {
        1
    } else {
        options.samples.unwrap_or(tier.samples).max(1)
    };
    let jitter = options.jitter.unwrap_or(tier.jitter);

    let base_seed = options.seed.unwrap_or_else(|| rand::thread_rng().r#gen());
    let mut master_rng = StdRng::seed_from_u64(base_seed);

    let legal = get_legal_moves(&snapshot.board, side, mode);
    if legal.is_empty() {
        return XiangqiThinkResult {
            best_move: -1,
            score: -MATE_SCORE as f64,
            red_win_rate: if side == RED { 0.0 } else { 1.0 },
            advantage_text: format_advantage_text(if side == RED {
                -MATE_SCORE as f64
            } else {
                MATE_SCORE as f64
            }),
            candidates: Vec::new(),
            principal_variation: Vec::new(),
            average_depth: 0.0,
            nodes: 0,
            elapsed_ms: start.elapsed().as_millis() as u64,
            samples_completed: 0,
            level: tier.level,
            no_moves: true,
        };
    }

    let sample_seeds: Vec<u64> = (0..samples).map(|_| master_rng.r#gen()).collect();
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8)
        .min(samples)
        .max(1);
    let per_sample_budget = if samples == 1 {
        time_total
    } else {
        ((time_total as f64 * cores as f64) / samples as f64)
            .ceil()
            .max(70.0) as u64
    };

    let mut world_results: Vec<RootSearchResult> = (0..samples)
        .map(|_| RootSearchResult::default())
        .collect();

    if samples == 1 {
        let mut rng = StdRng::seed_from_u64(sample_seeds[0]);
        let (mut wb, mut wt) = build_sampled_world(
            &snapshot.board,
            &snapshot.seen_red,
            &snapshot.seen_black,
            mode,
            &mut rng,
        );
        world_results[0] = search_root(
            &mut wb,
            &mut wt,
            side,
            mode,
            per_sample_budget,
            max_depth,
            cancel,
        );
    } else {
        let global_deadline = start + Duration::from_millis((time_total as f64 * 1.35) as u64);
        let chunk_size = samples.div_ceil(cores);
        std::thread::scope(|scope| {
            for (chunk_idx, chunk) in world_results.chunks_mut(chunk_size).enumerate() {
                let start_k = chunk_idx * chunk_size;
                let seeds = &sample_seeds[start_k..start_k + chunk.len()];
                let board = &snapshot.board;
                let seen_red = &snapshot.seen_red;
                let seen_black = &snapshot.seen_black;
                scope.spawn(move || {
                    for (offset, slot) in chunk.iter_mut().enumerate() {
                        let k = start_k + offset;
                        if cancel.is_cancelled() || (k > 0 && Instant::now() > global_deadline) {
                            break;
                        }
                        let mut rng = StdRng::seed_from_u64(seeds[offset]);
                        let (mut wb, mut wt) =
                            build_sampled_world(board, seen_red, seen_black, mode, &mut rng);
                        *slot = search_root(
                            &mut wb,
                            &mut wt,
                            side,
                            mode,
                            per_sample_budget,
                            max_depth,
                            cancel,
                        );
                    }
                });
            }
        });
    }

    let mut move_index = HashMap::with_capacity(legal.len());
    for (i, &mv) in legal.iter().enumerate() {
        move_index.insert(mv, i);
    }

    let mut sum_score = vec![0.0f64; legal.len()];
    let mut sum_wr = vec![0.0f64; legal.len()];
    let mut done = 0u32;
    let mut total_nodes = 0u64;
    let mut depth_sum = 0.0f64;
    let mut best_pv_moves: Vec<i32> = Vec::new();

    for res in &world_results {
        if res.move_scores.is_empty() {
            continue;
        }
        for &(mv, sc) in &res.move_scores {
            if let Some(&idx) = move_index.get(&mv) {
                let clamped = if mode == XiangqiMode::Normal {
                    sc
                } else {
                    sc.clamp(-2400, 2400)
                };
                sum_score[idx] += clamped as f64;
                sum_wr[idx] += sigmoid(sc as f64 / 340.0);
            }
        }
        if best_pv_moves.is_empty() && !res.pv_moves.is_empty() {
            best_pv_moves = res.pv_moves.clone();
        }
        total_nodes += res.nodes;
        depth_sum += res.depth as f64;
        done += 1;
    }

    let mut candidates = Vec::with_capacity(legal.len());
    for (i, &mv) in legal.iter().enumerate() {
        let mut avg = if done > 0 {
            sum_score[i] / done as f64
        } else {
            0.0
        };
        let avg_wr = if done > 0 {
            sum_wr[i] / done as f64
        } else {
            0.5
        };
        if jitter > 0 {
            let r: f64 = master_rng.r#gen::<f64>() * 2.0 - 1.0;
            avg += r * jitter as f64;
        }
        let desc = describe_move(&snapshot.board, mv);
        let label = if mode == XiangqiMode::Normal {
            desc.chinese_notation
        } else {
            format!("{} {}", desc.piece_name, desc.coord_notation)
        };
        candidates.push(CandidateMove {
            from: move_from(mv) as i32,
            to: move_to(mv) as i32,
            score: avg,
            win_rate: avg_wr,
            label,
            coord: desc.coord_notation,
        });
    }

    if mode == XiangqiMode::Normal {
        candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    } else {
        candidates.sort_by(|a, b| {
            b.win_rate
                .total_cmp(&a.win_rate)
                .then_with(|| b.score.total_cmp(&a.score))
        });
    }

    let best_from = candidates[0].from as usize;
    let best_to = candidates[0].to as usize;
    let best_score = candidates[0].score;
    let best_win_rate = candidates[0].win_rate;
    let best_mv = super::rules::encode_move(best_from, best_to);
    let prob_side = if mode == XiangqiMode::Normal {
        sigmoid(best_score / 340.0)
    } else {
        best_win_rate
    };
    let red_wr = if side == RED {
        prob_side
    } else {
        1.0 - prob_side
    };
    let red_cp = if side == RED { best_score } else { -best_score };

    let pv = if options.with_pv && !cancel.is_cancelled() {
        let mut pv_rng = StdRng::seed_from_u64(master_rng.r#gen());
        build_spoiler_safe_pv(
            snapshot,
            best_mv,
            &best_pv_moves,
            options.pv_plies,
            &mut pv_rng,
            cancel,
        )
    } else {
        Vec::new()
    };

    if !options.all_candidates && candidates.len() > 5 {
        candidates.truncate(5);
    }

    XiangqiThinkResult {
        best_move: best_mv,
        score: best_score,
        red_win_rate: red_wr,
        advantage_text: format_advantage_text(red_cp),
        candidates,
        principal_variation: pv,
        average_depth: if done > 0 {
            depth_sum / done as f64
        } else {
            0.0
        },
        nodes: total_nodes,
        elapsed_ms: start.elapsed().as_millis() as u64,
        samples_completed: done,
        level: tier.level,
        no_moves: false,
    }
}

pub fn grade_move(
    before_snapshot: &XiangqiSnapshot,
    ply_index: i32,
    move_record: &XiangqiMoveRecord,
    level: i32,
    cancel: &CancelToken,
) -> MoveGradeResult {
    let tier = get_tier(level);
    let mode = before_snapshot.mode;
    let opts = XiangqiThinkOptions {
        level: tier.level,
        time_ms: Some(if mode == XiangqiMode::Normal {
            tier.time_ms.min(420)
        } else {
            tier.time_ms.min(520)
        }),
        samples: Some(if mode == XiangqiMode::Normal {
            1
        } else {
            tier.samples.clamp(4, 8)
        }),
        max_depth: Some(tier.depth.min(4)),
        jitter: Some(0),
        with_pv: false,
        pv_plies: 0,
        all_candidates: true,
        seed: None,
    };

    let r = think(before_snapshot, &opts, cancel);
    let move_label = if mode == XiangqiMode::Normal {
        move_record.chinese_notation.clone()
    } else {
        format!("{} {}", move_record.piece_name, move_record.coord_notation)
    };

    if r.candidates.is_empty() {
        return MoveGradeResult {
            ply_index,
            side: before_snapshot.side_to_move,
            from: move_record.from,
            to: move_record.to,
            move_label: move_label.clone(),
            delta: 0.0,
            grade: MoveGrade::Ok,
            best_score: 0.0,
            chosen_score: 0.0,
            first_win_rate: 0.5,
            best_from: move_record.from,
            best_to: move_record.to,
            best_move_label: move_label,
        };
    }

    let best_cand = &r.candidates[0];
    let best_sc = best_cand.score;
    let mut chosen_sc = best_sc;
    let mut chosen_wr = best_cand.win_rate;

    for c in &r.candidates {
        if c.from == move_record.from && c.to == move_record.to {
            chosen_sc = c.score;
            chosen_wr = c.win_rate;
            break;
        }
    }

    let delta = (best_sc - chosen_sc).max(0.0);
    let grade = if delta <= 25.0 {
        MoveGrade::Good
    } else if delta <= 85.0 {
        MoveGrade::Ok
    } else if delta <= 200.0 {
        MoveGrade::Inaccuracy
    } else {
        MoveGrade::Blunder
    };

    let prob_side = if mode == XiangqiMode::Normal {
        sigmoid(chosen_sc / 340.0)
    } else {
        chosen_wr
    };
    let red_wr = if before_snapshot.side_to_move == RED {
        prob_side
    } else {
        1.0 - prob_side
    };

    MoveGradeResult {
        ply_index,
        side: before_snapshot.side_to_move,
        from: move_record.from,
        to: move_record.to,
        move_label,
        delta,
        grade,
        best_score: best_sc,
        chosen_score: chosen_sc,
        first_win_rate: red_wr,
        best_from: best_cand.from,
        best_to: best_cand.to,
        best_move_label: best_cand.label.clone(),
    }
}

pub fn analyze_game<F>(
    history: &[XiangqiSnapshot],
    level: i32,
    cancel: &CancelToken,
    mut on_progress: F,
) -> Option<GameAnalysisSummary>
where
    F: FnMut(usize, usize),
{
    let total_plies = history.len().saturating_sub(1);
    let mut plies = Vec::with_capacity(total_plies);
    let mut curve = Vec::with_capacity(total_plies + 1);
    curve.push(0.5);
    let (mut good, mut ok, mut inacc, mut blunder) = (0, 0, 0, 0);

    for i in 1..=total_plies {
        if cancel.is_cancelled() {
            return None;
        }
        let prev = &history[i - 1];
        let Some(ref mv) = history[i].last_move else {
            continue;
        };
        let graded = grade_move(prev, i as i32, mv, level, cancel);
        if cancel.is_cancelled() {
            return None;
        }
        curve.push(graded.first_win_rate.clamp(0.02, 0.98));
        match graded.grade {
            MoveGrade::Good => good += 1,
            MoveGrade::Ok => ok += 1,
            MoveGrade::Inaccuracy => inacc += 1,
            MoveGrade::Blunder => blunder += 1,
        }
        plies.push(graded);
        on_progress(i, total_plies);
    }

    let acc = if total_plies > 0 {
        (((good + ok) as f64) * 100.0 / (total_plies as f64)).round() as i32
    } else {
        100
    };
    Some(GameAnalysisSummary {
        total_plies: total_plies as i32,
        accuracy_percent: acc,
        good_count: good,
        ok_count: ok,
        inaccuracy_count: inacc,
        blunder_count: blunder,
        first_win_rate_curve: curve,
        plies,
    })
}
