use std::time::{Duration, Instant};

use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use crate::CancelToken;
use crate::xiangqi::models::{
    CandidateMove, GameAnalysisSummary, MoveGrade, MoveGradeResult, PvStep,
};

use super::rules::{
    BLACK, BOARD_CELLS, BOARD_SIZE, GomokuMoveRecord, GomokuRuleSet, GomokuSnapshot,
    check_renju_forbidden, coord_name, has_winning_line,
};

const WIN_SCORE: i32 = 10_000_000;
const TT_SIZE: usize = 1 << 16;
const TT_MASK: usize = TT_SIZE - 1;
const TT_EXACT: u8 = 1;
const TT_LOWER: u8 = 2;
const TT_UPPER: u8 = 3;
const DIRS: [(i32, i32); 4] = [(0, 1), (1, 0), (1, 1), (1, -1)];

#[derive(Clone, Copy)]
pub struct GomokuTier {
    pub level: i32,
    pub depth: i32,
    pub time_ms: u64,
    pub max_branch: usize,
    pub jitter: i32,
}

pub const GOMOKU_TIERS: [GomokuTier; 12] = [
    GomokuTier { level: 0, depth: 1, time_ms: 80, max_branch: 10, jitter: 0 },
    GomokuTier { level: 1, depth: 1, time_ms: 90, max_branch: 10, jitter: 2200 },
    GomokuTier { level: 2, depth: 2, time_ms: 140, max_branch: 12, jitter: 1200 },
    GomokuTier { level: 3, depth: 2, time_ms: 210, max_branch: 14, jitter: 550 },
    GomokuTier { level: 4, depth: 3, time_ms: 300, max_branch: 16, jitter: 220 },
    GomokuTier { level: 5, depth: 3, time_ms: 420, max_branch: 18, jitter: 60 },
    GomokuTier { level: 6, depth: 4, time_ms: 580, max_branch: 20, jitter: 0 },
    GomokuTier { level: 7, depth: 4, time_ms: 820, max_branch: 22, jitter: 0 },
    GomokuTier { level: 8, depth: 5, time_ms: 1150, max_branch: 24, jitter: 0 },
    GomokuTier { level: 9, depth: 6, time_ms: 1600, max_branch: 26, jitter: 0 },
    GomokuTier { level: 10, depth: 7, time_ms: 2200, max_branch: 28, jitter: 0 },
    GomokuTier { level: 11, depth: 8, time_ms: 2800, max_branch: 30, jitter: 0 },
];

pub fn get_tier(level: i32) -> GomokuTier {
    GOMOKU_TIERS[level.clamp(1, 11) as usize]
}

const ZOBRIST: ([[u64; BOARD_CELLS]; 2], u64) = build_zobrist();

const fn splitmix64(x: &mut u64) -> u64 {
    *x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const fn build_zobrist() -> ([[u64; BOARD_CELLS]; 2], u64) {
    let mut st = 0x517C_C1B7_2722_0A95u64;
    let mut tbl = [[0u64; BOARD_CELLS]; 2];
    let mut s = 0;
    while s < 2 {
        let mut i = 0;
        while i < BOARD_CELLS {
            tbl[s][i] = splitmix64(&mut st);
            i += 1;
        }
        s += 1;
    }
    let side = splitmix64(&mut st);
    (tbl, side)
}

#[inline]
fn side_idx(side: i32) -> usize {
    if side == BLACK { 0 } else { 1 }
}

fn compute_hash(board: &[i8], side: i32) -> u64 {
    let mut h = 0u64;
    for (i, &c) in board.iter().take(BOARD_CELLS).enumerate() {
        if c == BLACK as i8 {
            h ^= ZOBRIST.0[0][i];
        } else if c == -BLACK as i8 {
            h ^= ZOBRIST.0[1][i];
        }
    }
    if side != BLACK {
        h ^= ZOBRIST.1;
    }
    h
}

#[derive(Clone, Debug)]
pub struct GomokuThinkOptions {
    pub level: i32,
    pub max_depth: Option<i32>,
    pub time_ms: Option<u64>,
    pub jitter: Option<i32>,
    pub with_pv: bool,
    pub pv_plies: usize,
    pub all_candidates: bool,
    pub seed: Option<u64>,
}

impl Default for GomokuThinkOptions {
    fn default() -> Self {
        Self {
            level: 5,
            max_depth: None,
            time_ms: None,
            jitter: None,
            with_pv: false,
            pv_plies: 5,
            all_candidates: false,
            seed: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct GomokuThinkResult {
    pub best_cell: i32,
    pub score: f64,
    pub black_win_rate: f64,
    pub advantage_text: String,
    pub candidates: Vec<CandidateMove>,
    pub principal_variation: Vec<PvStep>,
    pub depth: f64,
    pub nodes: u64,
    pub elapsed_ms: u64,
    pub level: i32,
    pub no_moves: bool,
}

#[inline]
fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

pub fn format_advantage_text(black_score: f64) -> String {
    if black_score.abs() > (WIN_SCORE / 2) as f64 {
        return if black_score > 0.0 {
            "黑方必胜".into()
        } else {
            "白方必胜".into()
        };
    }
    let adv = black_score / 4000.0;
    if adv.abs() < 0.25 {
        return "均势".into();
    }
    if adv > 0.0 {
        format!("黑优 +{:.1}", adv.abs())
    } else {
        format!("白优 +{:.1}", adv.abs())
    }
}

/// Evaluates local pattern strength of placing `side` at empty square `cell`.
fn point_tactical_score(board: &[i8], cell: usize, side: i32, rules: GomokuRuleSet) -> i32 {
    let r = (cell / BOARD_SIZE) as i32;
    let c = (cell % BOARD_SIZE) as i32;
    let s = side as i8;

    let mut total = 0i32;
    let mut live_threes = 0;
    let mut fours = 0;

    for &(dr, dc) in &DIRS {
        // Count consecutive stones + 1-gap extension on both sides
        let mut cnt = 1i32;
        let mut open_ends = 0i32;
        let mut gap_cnt_pos = 0i32;
        let mut gap_cnt_neg = 0i32;

        // Forward direction
        let mut nr = r + dr;
        let mut nc = c + dc;
        while (0..BOARD_SIZE as i32).contains(&nr) && (0..BOARD_SIZE as i32).contains(&nc) {
            let v = board[(nr as usize) * BOARD_SIZE + (nc as usize)];
            if v == s {
                cnt += 1;
                nr += dr;
                nc += dc;
            } else {
                if v == 0 {
                    open_ends += 1;
                    // Look one past empty gap for jump-three / jump-four
                    let gr = nr + dr;
                    let gc = nc + dc;
                    let mut kr = gr;
                    let mut kc = gc;
                    while (0..BOARD_SIZE as i32).contains(&kr)
                        && (0..BOARD_SIZE as i32).contains(&kc)
                        && board[(kr as usize) * BOARD_SIZE + (kc as usize)] == s
                    {
                        gap_cnt_pos += 1;
                        kr += dr;
                        kc += dc;
                    }
                }
                break;
            }
        }

        // Backward direction
        nr = r - dr;
        nc = c - dc;
        while (0..BOARD_SIZE as i32).contains(&nr) && (0..BOARD_SIZE as i32).contains(&nc) {
            let v = board[(nr as usize) * BOARD_SIZE + (nc as usize)];
            if v == s {
                cnt += 1;
                nr -= dr;
                nc -= dc;
            } else {
                if v == 0 {
                    open_ends += 1;
                    let mut kr = nr - dr;
                    let mut kc = nc - dc;
                    while (0..BOARD_SIZE as i32).contains(&kr)
                        && (0..BOARD_SIZE as i32).contains(&kc)
                        && board[(kr as usize) * BOARD_SIZE + (kc as usize)] == s
                    {
                        gap_cnt_neg += 1;
                        kr -= dr;
                        kc -= dc;
                    }
                }
                break;
            }
        }

        let is_win = if rules == GomokuRuleSet::RenjuForbidden && side == BLACK {
            cnt == 5
        } else {
            cnt >= 5
        };
        if is_win {
            return WIN_SCORE;
        }

        let best_jump = gap_cnt_pos.max(gap_cnt_neg);
        if cnt == 4 {
            if open_ends == 2 {
                total += 120_000;
                fours += 2;
            } else if open_ends == 1 {
                total += 14_000;
                fours += 1;
            }
        } else if cnt + best_jump >= 4 && open_ends >= 1 {
            total += 11_000;
            fours += 1;
        } else if cnt == 3 {
            if open_ends == 2 {
                total += 10_000;
                live_threes += 1;
            } else if open_ends == 1 {
                total += 1_200;
            }
        } else if cnt + best_jump == 3 && open_ends == 2 {
            total += 6_500;
            live_threes += 1;
        } else if cnt == 2 {
            if open_ends == 2 {
                total += 800;
            } else if open_ends == 1 {
                total += 120;
            }
        } else if cnt == 1 && open_ends == 2 {
            total += 40;
        }
    }

    if fours >= 2 {
        total += 90_000;
    } else if fours >= 1 && live_threes >= 1 {
        total += 75_000;
    } else if live_threes >= 2 {
        total += 35_000;
    }

    // Gentle center preference
    let center_dist = (r - 7).abs().max((c - 7).abs());
    total + (7 - center_dist) * 8
}

/// Evaluates the full board from Black's perspective (+ favors Black, - favors White).
fn evaluate_board(board: &[i8]) -> i32 {
    let mut score = 0i32;

    // Scan all 4 line families (horizontal, vertical, diag-down-right, diag-down-left)
    // Rows
    for r in 0..BOARD_SIZE {
        score += eval_line(board, r as i32, 0, 0, 1);
    }
    // Cols
    for c in 0..BOARD_SIZE {
        score += eval_line(board, 0, c as i32, 1, 0);
    }
    // Diagonals down-right
    for r in 0..BOARD_SIZE {
        score += eval_line(board, r as i32, 0, 1, 1);
    }
    for c in 1..BOARD_SIZE {
        score += eval_line(board, 0, c as i32, 1, 1);
    }
    // Diagonals down-left
    for c in 0..BOARD_SIZE {
        score += eval_line(board, 0, c as i32, 1, -1);
    }
    for r in 1..BOARD_SIZE {
        score += eval_line(board, r as i32, (BOARD_SIZE - 1) as i32, 1, -1);
    }

    score
}

fn eval_line(board: &[i8], mut r: i32, mut c: i32, dr: i32, dc: i32) -> i32 {
    let mut line = [2i8; BOARD_SIZE + 2];
    let mut len = 1usize;
    while (0..BOARD_SIZE as i32).contains(&r) && (0..BOARD_SIZE as i32).contains(&c) {
        line[len] = board[(r as usize) * BOARD_SIZE + (c as usize)];
        len += 1;
        r += dr;
        c += dc;
    }
    if len < 6 {
        return 0; // line length < 5 cells
    }
    line[len] = 2;

    let mut score = 0i32;
    let mut i = 1usize;
    while i < len {
        let s = line[i];
        if s == 0 {
            i += 1;
            continue;
        }
        let start = i;
        while i < len && line[i] == s {
            i += 1;
        }
        let run = i - start;
        let left_open = line[start - 1] == 0;
        let right_open = line[i] == 0;
        let open = (left_open as i32) + (right_open as i32);

        let val = if run >= 5 {
            1_000_000
        } else if run == 4 {
            match open {
                2 => 90_000,
                1 => 12_000,
                _ => 0,
            }
        } else if run == 3 {
            match open {
                2 => 8_500,
                1 => 950,
                _ => 0,
            }
        } else if run == 2 {
            match open {
                2 => 650,
                1 => 90,
                _ => 0,
            }
        } else {
            match open {
                2 => 30,
                1 => 5,
                _ => 0,
            }
        };
        if s == BLACK as i8 {
            score += val;
        } else {
            score -= val;
        }
    }
    score
}

/// Stack-allocated candidate list (zero heap allocation inside Alpha-Beta search!).
#[derive(Clone, Copy)]
struct GomokuMoveList {
    items: [(u8, i32); BOARD_CELLS],
    len: usize,
}

impl GomokuMoveList {
    #[inline]
    const fn new() -> Self {
        Self {
            items: [(0, 0); BOARD_CELLS],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, cell: usize, score: i32) {
        if self.len < BOARD_CELLS {
            self.items[self.len] = (cell as u8, score);
            self.len += 1;
        }
    }

    #[inline]
    fn as_slice(&self) -> &[(u8, i32)] {
        &self.items[..self.len]
    }

    #[inline]
    fn as_mut_slice(&mut self) -> &mut [(u8, i32)] {
        &mut self.items[..self.len]
    }
}

fn generate_candidates_stack(
    board: &mut [i8; BOARD_CELLS],
    side: i32,
    rules: GomokuRuleSet,
    limit: usize,
) -> GomokuMoveList {
    let mut out = GomokuMoveList::new();
    let mut has_any = false;
    let mut near = [false; BOARD_CELLS];

    for idx in 0..BOARD_CELLS {
        if board[idx] != 0 {
            has_any = true;
            let r = (idx / BOARD_SIZE) as i32;
            let c = (idx % BOARD_SIZE) as i32;
            let r0 = (r - 2).max(0);
            let r1 = (r + 2).min(BOARD_SIZE as i32 - 1);
            let c0 = (c - 2).max(0);
            let c1 = (c + 2).min(BOARD_SIZE as i32 - 1);
            for nr in r0..=r1 {
                let row_off = (nr as usize) * BOARD_SIZE;
                for nc in c0..=c1 {
                    let nidx = row_off + (nc as usize);
                    if board[nidx] == 0 {
                        near[nidx] = true;
                    }
                }
            }
        }
    }

    if !has_any {
        out.push(7 * BOARD_SIZE + 7, 1000);
        return out;
    }

    for idx in 0..BOARD_CELLS {
        if !near[idx] {
            continue;
        }
        if rules == GomokuRuleSet::RenjuForbidden
            && side == BLACK
            && check_renju_forbidden(board, idx).is_some()
        {
            continue;
        }
        let atk = point_tactical_score(board, idx, side, rules);
        let def = point_tactical_score(board, idx, -side, rules);
        let prio = if atk >= WIN_SCORE {
            WIN_SCORE * 2
        } else if def >= WIN_SCORE {
            WIN_SCORE + 500_000
        } else {
            atk + (def * 9 / 10)
        };
        out.push(idx, prio);
    }

    out.as_mut_slice().sort_unstable_by(|a, b| b.1.cmp(&a.1));
    if out.len > limit {
        out.len = limit;
    }
    out
}

#[derive(Clone, Copy, Default)]
struct TtEntry {
    key: u64,
    score: i32,
    best_cell: i16,
    depth: i8,
    flag: u8,
}

struct SearchCtx<'a> {
    rules: GomokuRuleSet,
    deadline: Instant,
    cancel: &'a CancelToken,
    max_branch: usize,
    tt: Vec<TtEntry>,
    nodes: u64,
    aborted: bool,
}

impl<'a> SearchCtx<'a> {
    fn new(rules: GomokuRuleSet, time_ms: u64, max_branch: usize, cancel: &'a CancelToken) -> Self {
        Self {
            rules,
            deadline: Instant::now() + Duration::from_millis(time_ms),
            cancel,
            max_branch,
            tt: vec![TtEntry::default(); TT_SIZE],
            nodes: 0,
            aborted: false,
        }
    }

    #[inline]
    fn check_abort(&mut self) -> bool {
        self.nodes += 1;
        if (self.nodes & 255) == 0
            && (self.cancel.is_cancelled() || Instant::now() >= self.deadline)
        {
            self.aborted = true;
        }
        self.aborted
    }
}

#[allow(clippy::too_many_arguments)]
fn negamax(
    board: &mut [i8; BOARD_CELLS],
    side: i32,
    depth: i32,
    mut alpha: i32,
    mut beta: i32,
    ply: i32,
    hash: u64,
    ctx: &mut SearchCtx<'_>,
) -> i32 {
    if ctx.check_abort() {
        return 0;
    }

    let orig_alpha = alpha;
    let mut tt_move = -1i16;
    {
        let entry = ctx.tt[(hash as usize) & TT_MASK];
        if entry.flag != 0 && entry.key == hash {
            tt_move = entry.best_cell;
            if (entry.depth as i32) >= depth {
                let sc = entry.score;
                if entry.flag == TT_EXACT {
                    return sc;
                }
                if entry.flag == TT_LOWER && sc > alpha {
                    alpha = sc;
                } else if entry.flag == TT_UPPER && sc < beta {
                    beta = sc;
                }
                if alpha >= beta {
                    return sc;
                }
            }
        }
    }

    if depth <= 0 {
        return side * evaluate_board(board);
    }

    let mut cands = generate_candidates_stack(board, side, ctx.rules, ctx.max_branch);
    if cands.len == 0 {
        return 0;
    }

    if tt_move >= 0
        && let Some(pos) = cands.as_slice().iter().position(|&(c, _)| c as i16 == tt_move)
    {
        cands.as_mut_slice()[..=pos].rotate_right(1);
    }

    let s_idx = side_idx(side);
    let mut best = -WIN_SCORE * 2;
    let mut best_cell = cands.items[0].0 as i16;

    for i in 0..cands.len {
        let cell = cands.items[i].0 as usize;
        board[cell] = side as i8;
        let sc = if has_winning_line(board, cell, side, ctx.rules) {
            WIN_SCORE - ply
        } else {
            let nh = hash ^ ZOBRIST.0[s_idx][cell] ^ ZOBRIST.1;
            if i == 0 {
                -negamax(board, -side, depth - 1, -beta, -alpha, ply + 1, nh, ctx)
            } else {
                let mut s = -negamax(board, -side, depth - 1, -alpha - 1, -alpha, ply + 1, nh, ctx);
                if !ctx.aborted && s > alpha && s < beta {
                    s = -negamax(board, -side, depth - 1, -beta, -alpha, ply + 1, nh, ctx);
                }
                s
            }
        };
        board[cell] = 0;

        if ctx.aborted {
            return 0;
        }
        if sc > best {
            best = sc;
            best_cell = cell as i16;
        }
        if sc > alpha {
            alpha = sc;
            if alpha >= beta {
                ctx.tt[(hash as usize) & TT_MASK] = TtEntry {
                    key: hash,
                    score: beta,
                    best_cell,
                    depth: depth as i8,
                    flag: TT_LOWER,
                };
                return beta;
            }
        }
    }

    ctx.tt[(hash as usize) & TT_MASK] = TtEntry {
        key: hash,
        score: best,
        best_cell,
        depth: depth as i8,
        flag: if best <= orig_alpha {
            TT_UPPER
        } else {
            TT_EXACT
        },
    };
    best
}

pub fn think(
    snapshot: &GomokuSnapshot,
    options: &GomokuThinkOptions,
    cancel: &CancelToken,
) -> GomokuThinkResult {
    let start = Instant::now();
    let tier = get_tier(options.level);
    let max_depth = options.max_depth.unwrap_or(tier.depth);
    let time_ms = options.time_ms.unwrap_or(tier.time_ms);
    let jitter = options.jitter.unwrap_or(tier.jitter);
    let side = snapshot.side_to_move;

    let mut board = snapshot.board;

    let root_cands = generate_candidates_stack(
        &mut board,
        side,
        snapshot.rules,
        if options.all_candidates {
            40
        } else {
            tier.max_branch
        },
    );
    if root_cands.len == 0 {
        return GomokuThinkResult {
            best_cell: -1,
            score: 0.0,
            black_win_rate: 0.5,
            advantage_text: "无合法落点".into(),
            candidates: Vec::new(),
            principal_variation: Vec::new(),
            depth: 0.0,
            nodes: 0,
            elapsed_ms: start.elapsed().as_millis() as u64,
            level: tier.level,
            no_moves: true,
        };
    }

    let seed = options.seed.unwrap_or_else(|| rand::thread_rng().r#gen());
    let mut rng = StdRng::seed_from_u64(seed);
    let mut ctx = SearchCtx::new(snapshot.rules, time_ms, tier.max_branch, cancel);
    let h0 = compute_hash(&board, side);
    let s_idx = side_idx(side);

    let mut ordered = root_cands;
    let mut final_scores = root_cands;
    let mut completed_depth = 1i32;

    for d in 1..=max_depth {
        ctx.aborted = false;
        let mut iter_scores = GomokuMoveList::new();
        for &(cell_u8, _) in ordered.as_slice() {
            let cell = cell_u8 as usize;
            board[cell] = side as i8;
            let sc = if has_winning_line(&board, cell, side, snapshot.rules) {
                WIN_SCORE - 1
            } else {
                let nh = h0 ^ ZOBRIST.0[s_idx][cell] ^ ZOBRIST.1;
                -negamax(&mut board, -side, d - 1, -WIN_SCORE * 2, WIN_SCORE * 2, 1, nh, &mut ctx)
            };
            board[cell] = 0;
            if ctx.aborted {
                break;
            }
            iter_scores.push(cell, sc);
        }

        if ctx.aborted || iter_scores.len == 0 {
            break;
        }
        iter_scores.as_mut_slice().sort_unstable_by(|a, b| b.1.cmp(&a.1));
        final_scores = iter_scores;
        ordered = iter_scores;
        completed_depth = d;

        if final_scores.items[0].1 >= WIN_SCORE - 100 || Instant::now() >= ctx.deadline {
            break;
        }
    }

    let mut candidates: Vec<CandidateMove> = final_scores
        .as_slice()
        .iter()
        .map(|&(cell_u8, raw_sc)| {
            let cell = cell_u8 as usize;
            let mut sc = raw_sc as f64;
            if jitter > 0 && raw_sc.abs() < WIN_SCORE / 2 {
                sc += (rng.r#gen::<f64>() * 2.0 - 1.0) * jitter as f64;
            }
            let wr = sigmoid(sc / 8500.0);
            let cname = coord_name(cell);
            CandidateMove {
                from: cell as i32,
                to: cell as i32,
                score: sc,
                win_rate: wr,
                label: cname.clone(),
                coord: cname,
            }
        })
        .collect();
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));

    let best_cell = candidates[0].to;
    let best_score = candidates[0].score;
    let best_win_rate = candidates[0].win_rate;
    let black_score = if side == BLACK {
        best_score
    } else {
        -best_score
    };
    let black_wr = if side == BLACK {
        best_win_rate
    } else {
        1.0 - best_win_rate
    };

    // Extract PV from TT
    let mut pv = Vec::new();
    if options.with_pv && best_cell >= 0 {
        let mut pb = board;
        let mut ps = side;
        let mut ph = h0;
        for step in 0..options.pv_plies {
            let c = if step == 0 {
                best_cell as usize
            } else {
                let entry = ctx.tt[(ph as usize) & TT_MASK];
                if entry.flag != 0 && entry.key == ph && entry.best_cell >= 0 {
                    entry.best_cell as usize
                } else {
                    break;
                }
            };
            if c >= BOARD_CELLS || pb[c] != 0 {
                break;
            }
            pb[c] = ps as i8;
            let won = has_winning_line(&pb, c, ps, snapshot.rules);
            let cn = coord_name(c);
            pv.push(PvStep {
                side: ps,
                from: c as i32,
                to: c as i32,
                label: cn.clone(),
                coord: cn,
                capture_label: String::new(),
                is_check: won,
            });
            if won {
                break;
            }
            ph ^= ZOBRIST.0[side_idx(ps)][c] ^ ZOBRIST.1;
            ps = -ps;
        }
    }

    if !options.all_candidates && candidates.len() > 5 {
        candidates.truncate(5);
    }

    GomokuThinkResult {
        best_cell,
        score: best_score,
        black_win_rate: black_wr,
        advantage_text: format_advantage_text(black_score),
        candidates,
        principal_variation: pv,
        depth: completed_depth as f64,
        nodes: ctx.nodes,
        elapsed_ms: start.elapsed().as_millis() as u64,
        level: tier.level,
        no_moves: false,
    }
}

pub fn grade_move(
    before: &GomokuSnapshot,
    ply_index: i32,
    mv: &GomokuMoveRecord,
    level: i32,
    cancel: &CancelToken,
) -> MoveGradeResult {
    let tier = get_tier(level);
    let r = think(
        before,
        &GomokuThinkOptions {
            level: tier.level,
            max_depth: Some(tier.depth.min(4)),
            time_ms: Some(tier.time_ms.min(320)),
            jitter: Some(0),
            with_pv: false,
            pv_plies: 0,
            all_candidates: true,
            seed: None,
        },
        cancel,
    );
    if r.candidates.is_empty() {
        return MoveGradeResult {
            ply_index,
            side: before.side_to_move,
            from: mv.cell,
            to: mv.cell,
            move_label: mv.coord.clone(),
            delta: 0.0,
            grade: MoveGrade::Ok,
            best_score: 0.0,
            chosen_score: 0.0,
            first_win_rate: 0.5,
            best_from: mv.cell,
            best_to: mv.cell,
            best_move_label: mv.coord.clone(),
        };
    }

    let best = &r.candidates[0];
    let best_sc = best.score;
    let mut chosen_sc = best_sc;
    let mut chosen_wr = best.win_rate;
    let mut found = false;
    for c in &r.candidates {
        if c.to == mv.cell {
            chosen_sc = c.score;
            chosen_wr = c.win_rate;
            found = true;
            break;
        }
    }
    if !found {
        chosen_sc = best_sc - 8000.0;
        chosen_wr = sigmoid(chosen_sc / 8500.0);
    }

    let delta = (best_sc - chosen_sc).max(0.0);
    let grade = if delta <= 900.0 {
        MoveGrade::Good
    } else if delta <= 3200.0 {
        MoveGrade::Ok
    } else if delta <= 9000.0 {
        MoveGrade::Inaccuracy
    } else {
        MoveGrade::Blunder
    };
    let black_wr = if before.side_to_move == BLACK {
        chosen_wr
    } else {
        1.0 - chosen_wr
    };

    MoveGradeResult {
        ply_index,
        side: before.side_to_move,
        from: mv.cell,
        to: mv.cell,
        move_label: mv.coord.clone(),
        delta,
        grade,
        best_score: best_sc,
        chosen_score: chosen_sc,
        first_win_rate: black_wr,
        best_from: best.to,
        best_to: best.to,
        best_move_label: best.label.clone(),
    }
}

pub fn analyze_game<F>(
    history: &[GomokuSnapshot],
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
