use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum XiangqiMode {
    Normal = 0,
    SemiBlind = 1,
    FullBlind = 2,
}

impl XiangqiMode {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Normal,
            2 => Self::FullBlind,
            _ => Self::SemiBlind,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MoveGrade {
    Good = 0,
    Ok = 1,
    Inaccuracy = 2,
    Blunder = 3,
}

pub mod consts {
    pub const RED: i32 = 1;
    pub const BLACK: i32 = -1;

    pub const EMPTY: i32 = 0;
    pub const KING: i32 = 1;
    pub const ADVISOR: i32 = 2;
    pub const ELEPHANT: i32 = 3;
    pub const HORSE: i32 = 4;
    pub const ROOK: i32 = 5;
    pub const CANNON: i32 = 6;
    pub const PAWN: i32 = 7;

    pub const MATE_SCORE: i32 = 99_999;

    pub const INITIAL_COUNTS: [i32; 8] = [0, 1, 2, 2, 2, 2, 2, 5];
    pub const PIECE_VALUES: [i32; 8] = [0, 10_000, 185, 195, 430, 920, 465, 120];
    pub const RED_NAMES: [&str; 8] = ["", "帅", "仕", "相", "马", "车", "炮", "兵"];
    pub const BLACK_NAMES: [&str; 8] = ["", "将", "士", "象", "马", "车", "炮", "卒"];
    pub const RED_FILE_LABELS: [&str; 9] = ["九", "八", "七", "六", "五", "四", "三", "二", "一"];
    pub const BLACK_FILE_LABELS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    pub const RED_STEP_LABELS: [&str; 10] = ["", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    pub const FILE_LETTERS: &[u8; 9] = b"abcdefghi";
}

#[derive(Clone, Copy, Debug)]
pub struct XiangqiTier {
    pub level: i32,
    pub name: &'static str,
    pub depth: i32,
    pub time_ms: u64,
    pub samples: usize,
    pub jitter: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct MoveUndo {
    pub from: usize,
    pub to: usize,
    pub piece: i8,
    pub captured: i8,
    pub was_hidden: bool,
    pub truth_from: i8,
    pub captured_truth: i8,
    pub control_side: i32,
    pub true_side: i32,
    pub true_type: i32,
    pub converted: bool,
}

#[derive(Clone, Debug)]
pub struct MoveDescription {
    pub from: usize,
    pub to: usize,
    pub side: i32,
    pub is_hidden: bool,
    pub piece_name: String,
    pub chinese_notation: String,
    pub coord_notation: String,
    pub has_capture: bool,
    pub captured_side: i32,
    pub captured_hidden: bool,
    pub captured_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct XiangqiMoveRecord {
    pub from: i32,
    pub to: i32,
    pub side: i32,
    pub was_hidden: bool,
    pub slot_type: i32,
    pub revealed_type: i32,
    pub revealed_side: i32,
    pub converted: bool,
    pub captured_side: i32,
    pub captured_hidden: bool,
    pub captured_slot: i32,
    pub captured_type: i32,
    pub piece_name: String,
    pub chinese_notation: String,
    pub coord_notation: String,
    pub captured_name: String,
}

#[derive(Clone, Debug)]
pub struct PostMoveStatus {
    pub is_over: bool,
    pub winner: i32,
    pub reason: String,
    pub in_check: bool,
    pub self_exposed: bool,
}

/// Compact stack-allocated move list (zero heap allocation in search & move generation).
#[derive(Clone, Copy, Debug)]
pub struct MoveList {
    pub moves: [i32; 128],
    pub len: usize,
}

impl Default for MoveList {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl MoveList {
    #[inline]
    pub const fn new() -> Self {
        Self {
            moves: [0; 128],
            len: 0,
        }
    }

    #[inline]
    pub fn push(&mut self, mv: i32) {
        debug_assert!(self.len < 128);
        if self.len < 128 {
            self.moves[self.len] = mv;
            self.len += 1;
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[i32] {
        &self.moves[..self.len]
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [i32] {
        &mut self.moves[..self.len]
    }
}

impl std::ops::Deref for MoveList {
    type Target = [i32];
    #[inline]
    fn deref(&self) -> &[i32] {
        &self.moves[..self.len]
    }
}

impl std::ops::DerefMut for MoveList {
    #[inline]
    fn deref_mut(&mut self) -> &mut [i32] {
        &mut self.moves[..self.len]
    }
}

/// Full authoritative Xiangqi snapshot (contains `truth[90]`; kept strictly in local/host RAM,
/// NEVER serialized into public multiplayer snapshots!).
/// Uses compact stack-allocated `[i8; 90]` arrays instead of heap `Vec<i8>`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct XiangqiSnapshot {
    pub mode: XiangqiMode,
    #[serde(with = "crate::serde_fixed_board")]
    pub board: [i8; 90],
    #[serde(with = "crate::serde_fixed_board")]
    pub truth: [i8; 90],
    pub seen_red: [i32; 8],
    pub seen_black: [i32; 8],
    pub side_to_move: i32,
    pub last_move: Option<XiangqiMoveRecord>,
    pub is_over: bool,
    pub winner: i32,
    pub reason: String,
    pub in_check: bool,
    pub self_exposed: bool,
    pub no_progress_plies: i32,
}

#[derive(Clone, Debug)]
pub struct XiangqiThinkOptions {
    pub level: i32,
    pub max_depth: Option<i32>,
    pub time_ms: Option<u64>,
    pub samples: Option<usize>,
    pub jitter: Option<i32>,
    pub with_pv: bool,
    pub pv_plies: usize,
    pub all_candidates: bool,
    pub seed: Option<u64>,
}

impl Default for XiangqiThinkOptions {
    fn default() -> Self {
        Self {
            level: 5,
            max_depth: None,
            time_ms: None,
            samples: None,
            jitter: None,
            with_pv: false,
            pv_plies: 5,
            all_candidates: false,
            seed: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CandidateMove {
    pub from: i32,
    pub to: i32,
    pub score: f64,
    pub win_rate: f64,
    pub label: String,
    pub coord: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PvStep {
    pub side: i32,
    pub from: i32,
    pub to: i32,
    pub label: String,
    pub coord: String,
    pub capture_label: String,
    pub is_check: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct XiangqiThinkResult {
    pub best_move: i32,
    pub score: f64,
    pub red_win_rate: f64,
    pub advantage_text: String,
    pub candidates: Vec<CandidateMove>,
    pub principal_variation: Vec<PvStep>,
    pub average_depth: f64,
    pub nodes: u64,
    pub elapsed_ms: u64,
    pub samples_completed: u32,
    pub level: i32,
    pub no_moves: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MoveGradeResult {
    pub ply_index: i32,
    pub side: i32,
    pub from: i32,
    pub to: i32,
    pub move_label: String,
    pub delta: f64,
    pub grade: MoveGrade,
    pub best_score: f64,
    pub chosen_score: f64,
    pub first_win_rate: f64,
    pub best_from: i32,
    pub best_to: i32,
    pub best_move_label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameAnalysisSummary {
    pub total_plies: i32,
    pub accuracy_percent: i32,
    pub good_count: i32,
    pub ok_count: i32,
    pub inaccuracy_count: i32,
    pub blunder_count: i32,
    pub first_win_rate_curve: Vec<f64>,
    pub plies: Vec<MoveGradeResult>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct XiangqiSavePayload {
    pub version: u32,
    pub mode: XiangqiMode,
    pub human_side: i32,
    pub ai_level: i32,
    pub win_rate_history: Vec<f64>,
    pub history: Vec<XiangqiSnapshot>,
}
