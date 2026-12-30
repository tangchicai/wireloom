use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::gomoku::engine::{GomokuThinkOptions, GomokuThinkResult};
use crate::gomoku::rules::{
    self as g_rules, GomokuMoveRecord, GomokuRuleSet, GomokuSnapshot,
};
use crate::xiangqi::engine::{self as x_engine};
use crate::xiangqi::models::{
    CandidateMove, GameAnalysisSummary, PvStep, XiangqiMode, XiangqiMoveRecord,
    XiangqiSnapshot, XiangqiThinkOptions, XiangqiThinkResult, consts as x_consts,
};
use crate::xiangqi::rules::{self as x_rules};
use crate::{CancelToken, GameKind, MiniGameRegistry, PlayMode, SeatRole};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GomokuSavePayload {
    pub version: u32,
    pub rules: GomokuRuleSet,
    pub human_side: i32,
    pub ai_level: i32,
    pub win_rate_history: Vec<f64>,
    pub history: Vec<GomokuSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeatInfo {
    pub node_id: Vec<u8>,
    pub display_name: String,
    pub online: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OnlineRoomSummary {
    pub room_id: String,
    pub channel_id: String,
    pub game_kind: GameKind,
    pub variant: i32,
    pub host_node_id: Vec<u8>,
    pub host_name: String,
    pub target_node_id: Vec<u8>,
    pub first_player_name: String,
    pub first_player_node_id: Vec<u8>,
    pub second_player_name: String,
    pub second_player_node_id: Vec<u8>,
    pub spectator_count: u32,
    pub move_count: u32,
    pub is_over: bool,
    pub side_to_move: i32,
    pub status_text: String,
    pub your_role: SeatRole,
}

/// Sanitized public multiplayer state transmitted over QUIC `WireFrame`.
/// SECURITY INVARIANT: NEVER contains Xiangqi `Truth[90]`!
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PublicOnlineRoomState {
    pub room_id: String,
    pub channel_id: String,
    pub game_kind: GameKind,
    pub variant: i32,
    pub host_node_id: Vec<u8>,
    pub host_name: String,
    pub target_node_id: Vec<u8>,
    pub first_seat: Option<SeatInfo>,
    pub second_seat: Option<SeatInfo>,
    pub spectator_count: u32,
    pub side_to_move: i32,
    pub is_over: bool,
    pub winner: i32,
    pub reason: String,
    pub pending_undo_from: i32,
    pub pending_draw_from: i32,
    pub notice: String,
    // Xiangqi public fields (board without truth!)
    pub xiangqi_board: Vec<i8>,
    pub xiangqi_seen_red: [i32; 8],
    pub xiangqi_seen_black: [i32; 8],
    pub xiangqi_in_check: bool,
    pub xiangqi_self_exposed: bool,
    pub xiangqi_moves: Vec<XiangqiMoveRecord>,
    // Gomoku public fields
    pub gomoku_board: Vec<i8>,
    pub gomoku_winning_line: Vec<i32>,
    pub gomoku_moves: Vec<GomokuMoveRecord>,
}

impl PublicOnlineRoomState {
    pub fn role_for_node(&self, node_id: &[u8]) -> SeatRole {
        if let Some(ref f) = self.first_seat
            && f.node_id == node_id
        {
            return SeatRole::First;
        }
        if let Some(ref s) = self.second_seat
            && s.node_id == node_id
        {
            return SeatRole::Second;
        }
        SeatRole::Spectator
    }

    pub fn summary_for_node(&self, local_node_id: &[u8]) -> OnlineRoomSummary {
        let move_count = match self.game_kind {
            GameKind::Xiangqi => self.xiangqi_moves.len() as u32,
            GameKind::Gomoku => self.gomoku_moves.len() as u32,
        };
        let status_text = if self.is_over {
            if self.reason.is_empty() {
                "已结束".into()
            } else {
                format!("已结束 ({})", self.reason)
            }
        } else if self.first_seat.is_none() || self.second_seat.is_none() {
            "等待应战".into()
        } else {
            match (self.game_kind, self.side_to_move) {
                (GameKind::Xiangqi, 1) => "红方走棋".into(),
                (GameKind::Xiangqi, _) => "黑方走棋".into(),
                (GameKind::Gomoku, 1) => "黑方落子".into(),
                (GameKind::Gomoku, _) => "白方落子".into(),
            }
        };
        OnlineRoomSummary {
            room_id: self.room_id.clone(),
            channel_id: self.channel_id.clone(),
            game_kind: self.game_kind,
            variant: self.variant,
            host_node_id: self.host_node_id.clone(),
            host_name: self.host_name.clone(),
            target_node_id: self.target_node_id.clone(),
            first_player_name: self
                .first_seat
                .as_ref()
                .map(|s| s.display_name.clone())
                .unwrap_or_default(),
            first_player_node_id: self
                .first_seat
                .as_ref()
                .map(|s| s.node_id.clone())
                .unwrap_or_default(),
            second_player_name: self
                .second_seat
                .as_ref()
                .map(|s| s.display_name.clone())
                .unwrap_or_default(),
            second_player_node_id: self
                .second_seat
                .as_ref()
                .map(|s| s.node_id.clone())
                .unwrap_or_default(),
            spectator_count: self.spectator_count,
            move_count,
            is_over: self.is_over,
            side_to_move: self.side_to_move,
            status_text,
            your_role: self.role_for_node(local_node_id),
        }
    }
}

pub enum HostedRoomState {
    Xiangqi {
        history: Vec<XiangqiSnapshot>,
    },
    Gomoku {
        history: Vec<GomokuSnapshot>,
    },
}

pub struct HostedRoom {
    pub room_id: String,
    pub channel_id: String,
    pub game_kind: GameKind,
    pub variant: i32,
    pub host_node_id: Vec<u8>,
    pub host_name: String,
    pub target_node_id: Vec<u8>,
    pub first_seat: Option<SeatInfo>,
    pub second_seat: Option<SeatInfo>,
    pub spectators: HashMap<Vec<u8>, String>,
    pub pending_undo_from: i32,
    pub pending_draw_from: i32,
    pub notice: String,
    pub state: HostedRoomState,
    pub last_activity_ms: u64,
}

impl HostedRoom {
    pub fn to_public_state(&self) -> PublicOnlineRoomState {
        match &self.state {
            HostedRoomState::Xiangqi { history } => {
                let cur = history.last().expect("xiangqi history non-empty");
                let moves = history
                    .iter()
                    .skip(1)
                    .filter_map(|s| s.last_move.clone())
                    .collect();
                PublicOnlineRoomState {
                    room_id: self.room_id.clone(),
                    channel_id: self.channel_id.clone(),
                    game_kind: GameKind::Xiangqi,
                    variant: cur.mode as i32,
                    host_node_id: self.host_node_id.clone(),
                    host_name: self.host_name.clone(),
                    target_node_id: self.target_node_id.clone(),
                    first_seat: self.first_seat.clone(),
                    second_seat: self.second_seat.clone(),
                    spectator_count: self.spectators.len() as u32,
                    side_to_move: cur.side_to_move,
                    is_over: cur.is_over,
                    winner: cur.winner,
                    reason: cur.reason.clone(),
                    pending_undo_from: self.pending_undo_from,
                    pending_draw_from: self.pending_draw_from,
                    notice: self.notice.clone(),
                    xiangqi_board: cur.board.to_vec(),
                    xiangqi_seen_red: cur.seen_red,
                    xiangqi_seen_black: cur.seen_black,
                    xiangqi_in_check: cur.in_check,
                    xiangqi_self_exposed: cur.self_exposed,
                    xiangqi_moves: moves,
                    gomoku_board: Vec::new(),
                    gomoku_winning_line: Vec::new(),
                    gomoku_moves: Vec::new(),
                }
            }
            HostedRoomState::Gomoku { history } => {
                let cur = history.last().expect("gomoku history non-empty");
                let moves = history
                    .iter()
                    .skip(1)
                    .filter_map(|s| s.last_move.clone())
                    .collect();
                PublicOnlineRoomState {
                    room_id: self.room_id.clone(),
                    channel_id: self.channel_id.clone(),
                    game_kind: GameKind::Gomoku,
                    variant: cur.rules as i32,
                    host_node_id: self.host_node_id.clone(),
                    host_name: self.host_name.clone(),
                    target_node_id: self.target_node_id.clone(),
                    first_seat: self.first_seat.clone(),
                    second_seat: self.second_seat.clone(),
                    spectator_count: self.spectators.len() as u32,
                    side_to_move: cur.side_to_move,
                    is_over: cur.is_over,
                    winner: cur.winner,
                    reason: cur.reason.clone(),
                    pending_undo_from: self.pending_undo_from,
                    pending_draw_from: self.pending_draw_from,
                    notice: self.notice.clone(),
                    xiangqi_board: Vec::new(),
                    xiangqi_seen_red: [0; 8],
                    xiangqi_seen_black: [0; 8],
                    xiangqi_in_check: false,
                    xiangqi_self_exposed: false,
                    xiangqi_moves: Vec::new(),
                    gomoku_board: cur.board.to_vec(),
                    gomoku_winning_line: cur.winning_line.clone(),
                    gomoku_moves: moves,
                }
            }
        }
    }

    pub fn role_of(&self, node_id: &[u8]) -> SeatRole {
        if let Some(ref f) = self.first_seat
            && f.node_id == node_id
        {
            return SeatRole::First;
        }
        if let Some(ref s) = self.second_seat
            && s.node_id == node_id
        {
            return SeatRole::Second;
        }
        SeatRole::Spectator
    }

    pub fn join_peer(&mut self, node_id: Vec<u8>, display_name: String, desired_role: &str) -> SeatRole {
        self.last_activity_ms = now_ms();
        // 1. Reclaim existing seat if same node_id
        if let Some(ref mut f) = self.first_seat
            && f.node_id == node_id
        {
            f.display_name = display_name;
            f.online = true;
            self.spectators.remove(&node_id);
            return SeatRole::First;
        }
        if let Some(ref mut s) = self.second_seat
            && s.node_id == node_id
        {
            s.display_name = display_name;
            s.online = true;
            self.spectators.remove(&node_id);
            return SeatRole::Second;
        }

        let want = desired_role.trim().to_ascii_lowercase();
        if want == "spectator" {
            self.spectators.insert(node_id, display_name);
            return SeatRole::Spectator;
        }

        // Direct challenge restriction: if target_node_id is set, only target can claim open player seat
        let allowed_to_play = self.target_node_id.is_empty()
            || self.target_node_id == node_id
            || self.host_node_id == node_id;

        if allowed_to_play {
            if (want == "first" || want == "red" || want == "black_first" || want == "auto")
                && self.first_seat.is_none()
            {
                self.first_seat = Some(SeatInfo {
                    node_id: node_id.clone(),
                    display_name: display_name.clone(),
                    online: true,
                });
                self.spectators.remove(&node_id);
                self.notice = format!("{display_name} 加入对局");
                return SeatRole::First;
            }
            if (want == "second" || want == "black" || want == "white" || want == "auto")
                && self.second_seat.is_none()
            {
                self.second_seat = Some(SeatInfo {
                    node_id: node_id.clone(),
                    display_name: display_name.clone(),
                    online: true,
                });
                self.spectators.remove(&node_id);
                self.notice = format!("{display_name} 应战加入对局");
                return SeatRole::Second;
            }
        }

        self.spectators.insert(node_id, display_name);
        SeatRole::Spectator
    }

    pub fn leave_peer(&mut self, node_id: &[u8]) {
        self.last_activity_ms = now_ms();
        self.spectators.remove(node_id);
        if let Some(ref mut f) = self.first_seat
            && f.node_id == node_id
        {
            f.online = false;
            self.notice = format!("{} 已离开（席位保留可重连）", f.display_name);
        }
        if let Some(ref mut s) = self.second_seat
            && s.node_id == node_id
        {
            s.online = false;
            self.notice = format!("{} 已离开（席位保留可重连）", s.display_name);
        }
    }

    pub fn apply_player_move(&mut self, node_id: &[u8], from: i32, to: i32) -> Result<(), String> {
        let role = self.role_of(node_id);
        let side = role.side_sign();
        if side == 0 {
            return Err("观战者不能走子".into());
        }
        if self.first_seat.is_none() || self.second_seat.is_none() {
            return Err("等待对手加入后方可落子".into());
        }
        self.last_activity_ms = now_ms();
        self.pending_undo_from = 0;
        self.pending_draw_from = 0;

        match &mut self.state {
            HostedRoomState::Xiangqi { history } => {
                let cur = history.last().ok_or("Empty room")?;
                if cur.is_over {
                    return Err("对局已结束".into());
                }
                if cur.side_to_move != side {
                    return Err("当前不是你的回合".into());
                }
                if !(0..90).contains(&from) || !(0..90).contains(&to) {
                    return Err("坐标越界".into());
                }
                let mv = x_rules::encode_move(from as usize, to as usize);
                let legal = x_rules::get_legal_moves(&cur.board, cur.side_to_move, cur.mode);
                if !legal.contains(&mv) {
                    return Err("非法着法".into());
                }
                let next = x_rules::apply_move_to_new_snapshot(cur, mv, Some(history));
                history.push(next);
                self.notice.clear();
                Ok(())
            }
            HostedRoomState::Gomoku { history } => {
                let cur = history.last().ok_or("Empty room")?;
                if cur.is_over {
                    return Err("对局已结束".into());
                }
                if cur.side_to_move != side {
                    return Err("当前不是你的回合".into());
                }
                let cell = to as usize;
                let next = g_rules::apply_move_to_new_snapshot(cur, cell)?;
                history.push(next);
                self.notice.clear();
                Ok(())
            }
        }
    }

    pub fn request_undo(&mut self, node_id: &[u8]) -> Result<(), String> {
        let side = self.role_of(node_id).side_sign();
        if side == 0 {
            return Err("观战者不能悔棋".into());
        }
        let hist_len = match &self.state {
            HostedRoomState::Xiangqi { history } => history.len(),
            HostedRoomState::Gomoku { history } => history.len(),
        };
        if hist_len <= 1 {
            return Err("尚无着法可悔".into());
        }
        self.pending_undo_from = side;
        self.notice = "对方请求悔棋，请同意或拒绝".into();
        Ok(())
    }

    pub fn respond_undo(&mut self, node_id: &[u8], accept: bool) -> Result<(), String> {
        let side = self.role_of(node_id).side_sign();
        if side == 0 || self.pending_undo_from == 0 || self.pending_undo_from == side {
            return Err("无待回应的悔棋请求".into());
        }
        let requester = self.pending_undo_from;
        self.pending_undo_from = 0;
        if !accept {
            self.notice = "对方拒绝了悔棋请求".into();
            return Ok(());
        }
        match &mut self.state {
            HostedRoomState::Xiangqi { history } => {
                // Roll back to requester's turn (1 or 2 plies) with full Truth restoration!
                if history.len() > 1 {
                    history.pop();
                }
                if history.len() > 1 && history.last().is_some_and(|s| s.side_to_move != requester) {
                    history.pop();
                }
            }
            HostedRoomState::Gomoku { history } => {
                if history.len() > 1 {
                    history.pop();
                }
                if history.len() > 1 && history.last().is_some_and(|s| s.side_to_move != requester) {
                    history.pop();
                }
            }
        }
        self.notice = "悔棋成功".into();
        Ok(())
    }

    pub fn request_draw(&mut self, node_id: &[u8]) -> Result<(), String> {
        let side = self.role_of(node_id).side_sign();
        if side == 0 {
            return Err("观战者不能求和".into());
        }
        self.pending_draw_from = side;
        self.notice = "对方提议和棋，请同意或拒绝".into();
        Ok(())
    }

    pub fn respond_draw(&mut self, node_id: &[u8], accept: bool) -> Result<(), String> {
        let side = self.role_of(node_id).side_sign();
        if side == 0 || self.pending_draw_from == 0 || self.pending_draw_from == side {
            return Err("无待回应的求和请求".into());
        }
        self.pending_draw_from = 0;
        if !accept {
            self.notice = "对方拒绝了和棋".into();
            return Ok(());
        }
        match &mut self.state {
            HostedRoomState::Xiangqi { history } => {
                if let Some(cur) = history.last_mut() {
                    cur.is_over = true;
                    cur.winner = 0;
                    cur.reason = "双方协议和棋".into();
                }
            }
            HostedRoomState::Gomoku { history } => {
                if let Some(cur) = history.last_mut() {
                    cur.is_over = true;
                    cur.winner = 0;
                    cur.reason = "双方协议和棋".into();
                }
            }
        }
        self.notice = "双方协议和棋".into();
        Ok(())
    }

    pub fn resign(&mut self, node_id: &[u8]) -> Result<(), String> {
        let side = self.role_of(node_id).side_sign();
        if side == 0 {
            return Err("观战者不能认输".into());
        }
        self.pending_undo_from = 0;
        self.pending_draw_from = 0;
        match &mut self.state {
            HostedRoomState::Xiangqi { history } => {
                if let Some(cur) = history.last_mut()
                    && !cur.is_over
                {
                    cur.is_over = true;
                    cur.winner = -side;
                    cur.reason = if side == x_consts::RED {
                        "红方认输".into()
                    } else {
                        "黑方认输".into()
                    };
                }
            }
            HostedRoomState::Gomoku { history } => {
                if let Some(cur) = history.last_mut()
                    && !cur.is_over
                {
                    cur.is_over = true;
                    cur.winner = -side;
                    cur.reason = if side == g_rules::BLACK {
                        "黑方认输".into()
                    } else {
                        "白方认输".into()
                    };
                }
            }
        }
        self.notice = "对局结束".into();
        Ok(())
    }
}

/// Unified render-ready snapshot of the active game session for typed Protobuf emission to all 5 UIs.
#[derive(Clone, Debug)]
pub struct UnifiedGameSnapshot {
    pub active_game: GameKind,
    pub play_mode: PlayMode,
    pub variant: i32,
    pub human_side: i32,
    pub ai_level: i32,
    pub assist_level: i32,
    pub auto_assist: bool,
    pub assist_allowed: bool,
    pub flipped: bool,
    pub side_to_move: i32,
    pub is_over: bool,
    pub winner: i32,
    pub reason: String,
    pub in_check: bool,
    pub self_exposed: bool,
    pub thinking: bool,
    pub assist_thinking: bool,
    pub review_running: bool,
    pub review_done_plies: u32,
    pub review_total_plies: u32,
    pub review_cursor: i32, // -1 = live board, >=0 = viewing historical ply
    pub total_plies: u32,
    pub notice: String,
    // Board state (active game)
    pub xiangqi_board: Vec<i8>,
    pub xiangqi_seen_red: [i32; 8],
    pub xiangqi_seen_black: [i32; 8],
    pub xiangqi_moves: Vec<XiangqiMoveRecord>,
    pub xiangqi_red_counts: (i32, i32, i32), // (hidden, revealed, total)
    pub xiangqi_black_counts: (i32, i32, i32),
    pub gomoku_board: Vec<i8>,
    pub gomoku_winning_line: Vec<i32>,
    pub gomoku_forbidden_cells: Vec<i32>,
    pub gomoku_moves: Vec<GomokuMoveRecord>,
    pub gomoku_counts: (i32, i32), // (black, white)
    // Assist & evaluation
    pub first_win_rate: f64,
    pub advantage_text: String,
    pub eval_depth: f64,
    pub eval_nodes: u64,
    pub eval_elapsed_ms: u64,
    pub eval_samples: u32,
    pub candidates: Vec<CandidateMove>,
    pub principal_variation: Vec<PvStep>,
    pub win_rate_history: Vec<f64>,
    pub review_summary: Option<GameAnalysisSummary>,
    // Online state
    pub active_room_id: String,
    pub active_room_channel: String,
    pub your_role: SeatRole,
    pub first_player_name: String,
    pub second_player_name: String,
    pub spectator_count: u32,
    pub pending_undo_from: i32,
    pub pending_draw_from: i32,
    pub channel_rooms: Vec<OnlineRoomSummary>,
    pub your_turn_alert: bool,
}

pub struct XiangqiSession {
    pub play_mode: PlayMode,
    pub mode: XiangqiMode,
    pub human_side: i32,
    pub ai_level: i32,
    pub auto_assist: bool,
    pub flipped: bool,
    pub history: Vec<XiangqiSnapshot>,
    pub review_cursor: Option<usize>,
    pub win_rate_history: Vec<f64>,
    pub latest_assist: Option<XiangqiThinkResult>,
    pub latest_review: Option<GameAnalysisSummary>,
    pub review_progress: (u32, u32),
    pub thinking: bool,
    pub assist_thinking: bool,
    pub review_running: bool,
    pub notice: String,
    pub active_room_id: Option<String>,
    pub ai_cancel: CancelToken,
    pub assist_cancel: CancelToken,
    pub review_cancel: CancelToken,
    pub generation: u64,
}

impl XiangqiSession {
    pub fn new() -> Self {
        let mut rng = rand::thread_rng();
        let init = x_rules::create_new_game(XiangqiMode::SemiBlind, &mut rng);
        Self {
            play_mode: PlayMode::SinglePlayer,
            mode: XiangqiMode::SemiBlind,
            human_side: x_consts::RED,
            ai_level: 5,
            auto_assist: false,
            flipped: false,
            history: vec![init],
            review_cursor: None,
            win_rate_history: vec![0.5],
            latest_assist: None,
            latest_review: None,
            review_progress: (0, 0),
            thinking: false,
            assist_thinking: false,
            review_running: false,
            notice: String::new(),
            active_room_id: None,
            ai_cancel: CancelToken::new(),
            assist_cancel: CancelToken::new(),
            review_cancel: CancelToken::new(),
            generation: 1,
        }
    }

    pub fn cancel_all_tasks(&mut self) {
        self.ai_cancel.cancel();
        self.assist_cancel.cancel();
        self.review_cancel.cancel();
        self.ai_cancel = CancelToken::new();
        self.assist_cancel = CancelToken::new();
        self.review_cancel = CancelToken::new();
        self.thinking = false;
        self.assist_thinking = false;
        self.review_running = false;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn current(&self) -> &XiangqiSnapshot {
        self.history.last().expect("xiangqi history non-empty")
    }

    pub fn viewed(&self) -> &XiangqiSnapshot {
        if let Some(idx) = self.review_cursor
            && idx < self.history.len()
        {
            return &self.history[idx];
        }
        self.current()
    }
}

impl Default for XiangqiSession {
    fn default() -> Self {
        Self::new()
    }
}

pub struct GomokuSession {
    pub play_mode: PlayMode,
    pub rules: GomokuRuleSet,
    pub human_side: i32,
    pub ai_level: i32,
    pub auto_assist: bool,
    pub flipped: bool,
    pub history: Vec<GomokuSnapshot>,
    pub review_cursor: Option<usize>,
    pub win_rate_history: Vec<f64>,
    pub latest_assist: Option<GomokuThinkResult>,
    pub latest_review: Option<GameAnalysisSummary>,
    pub review_progress: (u32, u32),
    pub thinking: bool,
    pub assist_thinking: bool,
    pub review_running: bool,
    pub notice: String,
    pub active_room_id: Option<String>,
    pub ai_cancel: CancelToken,
    pub assist_cancel: CancelToken,
    pub review_cancel: CancelToken,
    pub generation: u64,
}

impl GomokuSession {
    pub fn new() -> Self {
        Self {
            play_mode: PlayMode::SinglePlayer,
            rules: GomokuRuleSet::Freestyle,
            human_side: g_rules::BLACK,
            ai_level: 5,
            auto_assist: false,
            flipped: false,
            history: vec![g_rules::create_new_game(GomokuRuleSet::Freestyle)],
            review_cursor: None,
            win_rate_history: vec![0.5],
            latest_assist: None,
            latest_review: None,
            review_progress: (0, 0),
            thinking: false,
            assist_thinking: false,
            review_running: false,
            notice: String::new(),
            active_room_id: None,
            ai_cancel: CancelToken::new(),
            assist_cancel: CancelToken::new(),
            review_cancel: CancelToken::new(),
            generation: 1,
        }
    }

    pub fn cancel_all_tasks(&mut self) {
        self.ai_cancel.cancel();
        self.assist_cancel.cancel();
        self.review_cancel.cancel();
        self.ai_cancel = CancelToken::new();
        self.assist_cancel = CancelToken::new();
        self.review_cancel = CancelToken::new();
        self.thinking = false;
        self.assist_thinking = false;
        self.review_running = false;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn current(&self) -> &GomokuSnapshot {
        self.history.last().expect("gomoku history non-empty")
    }

    pub fn viewed(&self) -> &GomokuSnapshot {
        if let Some(idx) = self.review_cursor
            && idx < self.history.len()
        {
            return &self.history[idx];
        }
        self.current()
    }
}

impl Default for GomokuSession {
    fn default() -> Self {
        Self::new()
    }
}

/// Core runtime state for all local & channel-online mini-games.
pub struct GamesManager {
    pub registry: MiniGameRegistry,
    pub local_node_id: Vec<u8>,
    pub local_display_name: String,
    pub active_game: GameKind,
    pub xiangqi: XiangqiSession,
    pub gomoku: GomokuSession,
    pub hosted_rooms: HashMap<String, HostedRoom>,
    pub remote_rooms: HashMap<String, PublicOnlineRoomState>,
}

impl GamesManager {
    pub fn new(local_node_id: Vec<u8>, local_display_name: String) -> Self {
        Self {
            registry: MiniGameRegistry::new_default(),
            local_node_id,
            local_display_name,
            active_game: GameKind::Xiangqi,
            xiangqi: XiangqiSession::new(),
            gomoku: GomokuSession::new(),
            hosted_rooms: HashMap::new(),
            remote_rooms: HashMap::new(),
        }
    }

    pub fn update_identity(&mut self, node_id: Vec<u8>, display_name: String) {
        self.local_node_id = node_id;
        self.local_display_name = display_name;
    }

    pub fn create_hosted_room(
        &mut self,
        channel_id: String,
        game_kind: GameKind,
        variant: i32,
        host_side: i32,
        target_node_id: Vec<u8>,
    ) -> PublicOnlineRoomState {
        let mut rng = rand::thread_rng();
        let rand_tag: u32 = rng.r#gen();
        let room_id = format!("{}-{:08x}", game_kind.as_id(), rand_tag);
        let seat = SeatInfo {
            node_id: self.local_node_id.clone(),
            display_name: self.local_display_name.clone(),
            online: true,
        };
        let (first_seat, second_seat) = if host_side >= 0 {
            (Some(seat), None)
        } else {
            (None, Some(seat))
        };

        let state = match game_kind {
            GameKind::Xiangqi => HostedRoomState::Xiangqi {
                history: vec![x_rules::create_new_game(XiangqiMode::from_i32(variant), &mut rng)],
            },
            GameKind::Gomoku => HostedRoomState::Gomoku {
                history: vec![g_rules::create_new_game(GomokuRuleSet::from_i32(variant))],
            },
        };

        let room = HostedRoom {
            room_id: room_id.clone(),
            channel_id,
            game_kind,
            variant,
            host_node_id: self.local_node_id.clone(),
            host_name: self.local_display_name.clone(),
            target_node_id,
            first_seat,
            second_seat,
            spectators: HashMap::new(),
            pending_undo_from: 0,
            pending_draw_from: 0,
            notice: "已发起联机对局邀请，等待好友应战".into(),
            state,
            last_activity_ms: now_ms(),
        };
        let pub_state = room.to_public_state();
        self.hosted_rooms.insert(room_id.clone(), room);
        match game_kind {
            GameKind::Xiangqi => {
                self.xiangqi.cancel_all_tasks();
                self.xiangqi.play_mode = PlayMode::OnlineChannel;
                self.xiangqi.active_room_id = Some(room_id);
                self.xiangqi.flipped = host_side < 0;
                self.xiangqi.auto_assist = false;
                self.xiangqi.latest_assist = None;
                self.xiangqi.review_cursor = None;
            }
            GameKind::Gomoku => {
                self.gomoku.cancel_all_tasks();
                self.gomoku.play_mode = PlayMode::OnlineChannel;
                self.gomoku.active_room_id = Some(room_id);
                self.gomoku.flipped = false;
                self.gomoku.auto_assist = false;
                self.gomoku.latest_assist = None;
                self.gomoku.review_cursor = None;
            }
        }
        pub_state
    }

    pub fn upsert_remote_room(&mut self, state: PublicOnlineRoomState) {
        if state.host_node_id == self.local_node_id {
            return;
        }
        self.remote_rooms.insert(state.room_id.clone(), state);
    }

    pub fn remove_remote_room(&mut self, room_id: &str) {
        self.remote_rooms.remove(room_id);
        if self.xiangqi.active_room_id.as_deref() == Some(room_id) {
            self.xiangqi.active_room_id = None;
            self.xiangqi.notice = "联机房间已关闭".into();
        }
        if self.gomoku.active_room_id.as_deref() == Some(room_id) {
            self.gomoku.active_room_id = None;
            self.gomoku.notice = "联机房间已关闭".into();
        }
    }

    pub fn list_rooms_for_channel(&self, channel_id: &str) -> Vec<OnlineRoomSummary> {
        let mut out = Vec::new();
        for room in self.hosted_rooms.values() {
            if channel_id.is_empty() || room.channel_id == channel_id {
                out.push(room.to_public_state().summary_for_node(&self.local_node_id));
            }
        }
        for st in self.remote_rooms.values() {
            if channel_id.is_empty() || st.channel_id == channel_id {
                out.push(st.summary_for_node(&self.local_node_id));
            }
        }
        out.sort_by(|a, b| a.room_id.cmp(&b.room_id));
        out
    }

    pub fn compute_your_turn_alert(&self) -> bool {
        let check_pub = |st: &PublicOnlineRoomState| -> bool {
            if st.is_over {
                return false;
            }
            let role = st.role_for_node(&self.local_node_id);
            if role != SeatRole::Spectator
                && st.first_seat.is_some()
                && st.second_seat.is_some()
                && st.side_to_move == role.side_sign()
            {
                return true;
            }
            // Direct challenge waiting for us to accept
            if !st.target_node_id.is_empty()
                && st.target_node_id == self.local_node_id
                && (st.first_seat.is_none() || st.second_seat.is_none())
            {
                return true;
            }
            false
        };

        for r in self.hosted_rooms.values() {
            if check_pub(&r.to_public_state()) {
                return true;
            }
        }
        for st in self.remote_rooms.values() {
            if check_pub(st) {
                return true;
            }
        }
        false
    }

    pub fn is_assist_allowed(&self, game: GameKind) -> bool {
        match game {
            GameKind::Xiangqi => {
                if self.xiangqi.play_mode != PlayMode::OnlineChannel {
                    return true;
                }
                if let Some(ref rid) = self.xiangqi.active_room_id {
                    if let Some(r) = self.hosted_rooms.get(rid) {
                        return r.to_public_state().is_over;
                    }
                    if let Some(r) = self.remote_rooms.get(rid) {
                        return r.is_over;
                    }
                }
                false
            }
            GameKind::Gomoku => {
                if self.gomoku.play_mode != PlayMode::OnlineChannel {
                    return true;
                }
                if let Some(ref rid) = self.gomoku.active_room_id {
                    if let Some(r) = self.hosted_rooms.get(rid) {
                        return r.to_public_state().is_over;
                    }
                    if let Some(r) = self.remote_rooms.get(rid) {
                        return r.is_over;
                    }
                }
                false
            }
        }
    }

    pub fn snapshot(&self, channel_id: &str) -> UnifiedGameSnapshot {
        let rooms = self.list_rooms_for_channel(channel_id);
        let your_turn_alert = self.compute_your_turn_alert();

        match self.active_game {
            GameKind::Xiangqi => {
                let s = &self.xiangqi;
                let assist_allowed = self.is_assist_allowed(GameKind::Xiangqi);
                let assist_level = x_rules::get_assist_level(s.ai_level);
                if s.play_mode == PlayMode::OnlineChannel
                    && let Some(ref rid) = s.active_room_id
                {
                    let pub_opt = self
                        .hosted_rooms
                        .get(rid)
                        .map(|r| r.to_public_state())
                        .or_else(|| self.remote_rooms.get(rid).cloned());
                    if let Some(pub_st) = pub_opt {
                        let role = pub_st.role_for_node(&self.local_node_id);
                        let red_counts = x_rules::count_pieces(&pub_st.xiangqi_board, x_consts::RED);
                        let black_counts =
                            x_rules::count_pieces(&pub_st.xiangqi_board, x_consts::BLACK);
                        return UnifiedGameSnapshot {
                            active_game: GameKind::Xiangqi,
                            play_mode: PlayMode::OnlineChannel,
                            variant: pub_st.variant,
                            human_side: role.side_sign(),
                            ai_level: s.ai_level,
                            assist_level,
                            auto_assist: false,
                            assist_allowed,
                            flipped: s.flipped,
                            side_to_move: pub_st.side_to_move,
                            is_over: pub_st.is_over,
                            winner: pub_st.winner,
                            reason: pub_st.reason,
                            in_check: pub_st.xiangqi_in_check,
                            self_exposed: pub_st.xiangqi_self_exposed,
                            thinking: false,
                            assist_thinking: s.assist_thinking && assist_allowed,
                            review_running: s.review_running && assist_allowed,
                            review_done_plies: s.review_progress.0,
                            review_total_plies: s.review_progress.1,
                            review_cursor: -1,
                            total_plies: pub_st.xiangqi_moves.len() as u32,
                            notice: if !pub_st.notice.is_empty() {
                                pub_st.notice
                            } else {
                                s.notice.clone()
                            },
                            xiangqi_board: pub_st.xiangqi_board,
                            xiangqi_seen_red: pub_st.xiangqi_seen_red,
                            xiangqi_seen_black: pub_st.xiangqi_seen_black,
                            xiangqi_moves: pub_st.xiangqi_moves,
                            xiangqi_red_counts: red_counts,
                            xiangqi_black_counts: black_counts,
                            gomoku_board: Vec::new(),
                            gomoku_winning_line: Vec::new(),
                            gomoku_forbidden_cells: Vec::new(),
                            gomoku_moves: Vec::new(),
                            gomoku_counts: (0, 0),
                            first_win_rate: if assist_allowed {
                                s.latest_assist
                                    .as_ref()
                                    .map(|a| a.red_win_rate)
                                    .unwrap_or(0.5)
                            } else {
                                0.5
                            },
                            advantage_text: if assist_allowed {
                                s.latest_assist
                                    .as_ref()
                                    .map(|a| a.advantage_text.clone())
                                    .unwrap_or_default()
                            } else {
                                String::new()
                            },
                            eval_depth: 0.0,
                            eval_nodes: 0,
                            eval_elapsed_ms: 0,
                            eval_samples: 0,
                            candidates: if assist_allowed {
                                s.latest_assist
                                    .as_ref()
                                    .map(|a| a.candidates.clone())
                                    .unwrap_or_default()
                            } else {
                                Vec::new()
                            },
                            principal_variation: if assist_allowed {
                                s.latest_assist
                                    .as_ref()
                                    .map(|a| a.principal_variation.clone())
                                    .unwrap_or_default()
                            } else {
                                Vec::new()
                            },
                            win_rate_history: Vec::new(),
                            review_summary: if assist_allowed {
                                s.latest_review.clone()
                            } else {
                                None
                            },
                            active_room_id: pub_st.room_id,
                            active_room_channel: pub_st.channel_id,
                            your_role: role,
                            first_player_name: pub_st
                                .first_seat
                                .map(|x| x.display_name)
                                .unwrap_or_default(),
                            second_player_name: pub_st
                                .second_seat
                                .map(|x| x.display_name)
                                .unwrap_or_default(),
                            spectator_count: pub_st.spectator_count,
                            pending_undo_from: pub_st.pending_undo_from,
                            pending_draw_from: pub_st.pending_draw_from,
                            channel_rooms: rooms,
                            your_turn_alert,
                        };
                    }
                }

                let viewed = s.viewed();
                let moves: Vec<XiangqiMoveRecord> = s
                    .history
                    .iter()
                    .skip(1)
                    .filter_map(|h| h.last_move.clone())
                    .collect();
                let red_counts = x_rules::count_pieces(&viewed.board, x_consts::RED);
                let black_counts = x_rules::count_pieces(&viewed.board, x_consts::BLACK);
                let (wr, adv, depth, nodes, ms, samples, cands, pv) =
                    if let Some(ref a) = s.latest_assist {
                        (
                            a.red_win_rate,
                            a.advantage_text.clone(),
                            a.average_depth,
                            a.nodes,
                            a.elapsed_ms,
                            a.samples_completed,
                            a.candidates.clone(),
                            a.principal_variation.clone(),
                        )
                    } else {
                        (
                            s.win_rate_history.last().copied().unwrap_or(0.5),
                            String::new(),
                            0.0,
                            0,
                            0,
                            0,
                            Vec::new(),
                            Vec::new(),
                        )
                    };
                UnifiedGameSnapshot {
                    active_game: GameKind::Xiangqi,
                    play_mode: s.play_mode,
                    variant: viewed.mode as i32,
                    human_side: s.human_side,
                    ai_level: s.ai_level,
                    assist_level,
                    auto_assist: s.auto_assist,
                    assist_allowed,
                    flipped: s.flipped,
                    side_to_move: viewed.side_to_move,
                    is_over: viewed.is_over,
                    winner: viewed.winner,
                    reason: viewed.reason.clone(),
                    in_check: viewed.in_check,
                    self_exposed: viewed.self_exposed,
                    thinking: s.thinking,
                    assist_thinking: s.assist_thinking,
                    review_running: s.review_running,
                    review_done_plies: s.review_progress.0,
                    review_total_plies: s.review_progress.1,
                    review_cursor: s.review_cursor.map(|i| i as i32).unwrap_or(-1),
                    total_plies: moves.len() as u32,
                    notice: s.notice.clone(),
                    xiangqi_board: viewed.board.to_vec(),
                    xiangqi_seen_red: viewed.seen_red,
                    xiangqi_seen_black: viewed.seen_black,
                    xiangqi_moves: moves,
                    xiangqi_red_counts: red_counts,
                    xiangqi_black_counts: black_counts,
                    gomoku_board: Vec::new(),
                    gomoku_winning_line: Vec::new(),
                    gomoku_forbidden_cells: Vec::new(),
                    gomoku_moves: Vec::new(),
                    gomoku_counts: (0, 0),
                    first_win_rate: wr,
                    advantage_text: adv,
                    eval_depth: depth,
                    eval_nodes: nodes,
                    eval_elapsed_ms: ms,
                    eval_samples: samples,
                    candidates: cands,
                    principal_variation: pv,
                    win_rate_history: s.win_rate_history.clone(),
                    review_summary: s.latest_review.clone(),
                    active_room_id: String::new(),
                    active_room_channel: channel_id.to_string(),
                    your_role: if s.human_side >= 0 {
                        SeatRole::First
                    } else {
                        SeatRole::Second
                    },
                    first_player_name: if s.play_mode == PlayMode::SinglePlayer {
                        if s.human_side >= 0 {
                            self.local_display_name.clone()
                        } else {
                            format!("AI Lv.{}", s.ai_level)
                        }
                    } else {
                        "红方".into()
                    },
                    second_player_name: if s.play_mode == PlayMode::SinglePlayer {
                        if s.human_side < 0 {
                            self.local_display_name.clone()
                        } else {
                            format!("AI Lv.{}", s.ai_level)
                        }
                    } else {
                        "黑方".into()
                    },
                    spectator_count: 0,
                    pending_undo_from: 0,
                    pending_draw_from: 0,
                    channel_rooms: rooms,
                    your_turn_alert,
                }
            }
            GameKind::Gomoku => {
                let s = &self.gomoku;
                let assist_allowed = self.is_assist_allowed(GameKind::Gomoku);
                let assist_level = (s.ai_level + 1).clamp(2, 11);
                if s.play_mode == PlayMode::OnlineChannel
                    && let Some(ref rid) = s.active_room_id
                {
                    let pub_opt = self
                        .hosted_rooms
                        .get(rid)
                        .map(|r| r.to_public_state())
                        .or_else(|| self.remote_rooms.get(rid).cloned());
                    if let Some(pub_st) = pub_opt {
                        let role = pub_st.role_for_node(&self.local_node_id);
                        let counts = g_rules::count_stones(&pub_st.gomoku_board);
                        let forbidden = if !pub_st.is_over && pub_st.side_to_move == g_rules::BLACK {
                            g_rules::list_forbidden_cells(
                                &pub_st.gomoku_board,
                                GomokuRuleSet::from_i32(pub_st.variant),
                            )
                        } else {
                            Vec::new()
                        };
                        return UnifiedGameSnapshot {
                            active_game: GameKind::Gomoku,
                            play_mode: PlayMode::OnlineChannel,
                            variant: pub_st.variant,
                            human_side: role.side_sign(),
                            ai_level: s.ai_level,
                            assist_level,
                            auto_assist: false,
                            assist_allowed,
                            flipped: s.flipped,
                            side_to_move: pub_st.side_to_move,
                            is_over: pub_st.is_over,
                            winner: pub_st.winner,
                            reason: pub_st.reason,
                            in_check: false,
                            self_exposed: false,
                            thinking: false,
                            assist_thinking: s.assist_thinking && assist_allowed,
                            review_running: s.review_running && assist_allowed,
                            review_done_plies: s.review_progress.0,
                            review_total_plies: s.review_progress.1,
                            review_cursor: -1,
                            total_plies: pub_st.gomoku_moves.len() as u32,
                            notice: if !pub_st.notice.is_empty() {
                                pub_st.notice
                            } else {
                                s.notice.clone()
                            },
                            xiangqi_board: Vec::new(),
                            xiangqi_seen_red: [0; 8],
                            xiangqi_seen_black: [0; 8],
                            xiangqi_moves: Vec::new(),
                            xiangqi_red_counts: (0, 0, 0),
                            xiangqi_black_counts: (0, 0, 0),
                            gomoku_board: pub_st.gomoku_board,
                            gomoku_winning_line: pub_st.gomoku_winning_line,
                            gomoku_forbidden_cells: forbidden,
                            gomoku_moves: pub_st.gomoku_moves,
                            gomoku_counts: counts,
                            first_win_rate: 0.5,
                            advantage_text: String::new(),
                            eval_depth: 0.0,
                            eval_nodes: 0,
                            eval_elapsed_ms: 0,
                            eval_samples: 0,
                            candidates: Vec::new(),
                            principal_variation: Vec::new(),
                            win_rate_history: Vec::new(),
                            review_summary: None,
                            active_room_id: pub_st.room_id,
                            active_room_channel: pub_st.channel_id,
                            your_role: role,
                            first_player_name: pub_st
                                .first_seat
                                .map(|x| x.display_name)
                                .unwrap_or_default(),
                            second_player_name: pub_st
                                .second_seat
                                .map(|x| x.display_name)
                                .unwrap_or_default(),
                            spectator_count: pub_st.spectator_count,
                            pending_undo_from: pub_st.pending_undo_from,
                            pending_draw_from: pub_st.pending_draw_from,
                            channel_rooms: rooms,
                            your_turn_alert,
                        };
                    }
                }

                let viewed = s.viewed();
                let moves: Vec<GomokuMoveRecord> = s
                    .history
                    .iter()
                    .skip(1)
                    .filter_map(|h| h.last_move.clone())
                    .collect();
                let counts = g_rules::count_stones(&viewed.board);
                let forbidden = if !viewed.is_over && viewed.side_to_move == g_rules::BLACK {
                    g_rules::list_forbidden_cells(&viewed.board, viewed.rules)
                } else {
                    Vec::new()
                };
                let (wr, adv, depth, nodes, ms, cands, pv) = if let Some(ref a) = s.latest_assist {
                    (
                        a.black_win_rate,
                        a.advantage_text.clone(),
                        a.depth,
                        a.nodes,
                        a.elapsed_ms,
                        a.candidates.clone(),
                        a.principal_variation.clone(),
                    )
                } else {
                    (
                        s.win_rate_history.last().copied().unwrap_or(0.5),
                        String::new(),
                        0.0,
                        0,
                        0,
                        Vec::new(),
                        Vec::new(),
                    )
                };
                UnifiedGameSnapshot {
                    active_game: GameKind::Gomoku,
                    play_mode: s.play_mode,
                    variant: viewed.rules as i32,
                    human_side: s.human_side,
                    ai_level: s.ai_level,
                    assist_level,
                    auto_assist: s.auto_assist,
                    assist_allowed,
                    flipped: s.flipped,
                    side_to_move: viewed.side_to_move,
                    is_over: viewed.is_over,
                    winner: viewed.winner,
                    reason: viewed.reason.clone(),
                    in_check: false,
                    self_exposed: false,
                    thinking: s.thinking,
                    assist_thinking: s.assist_thinking,
                    review_running: s.review_running,
                    review_done_plies: s.review_progress.0,
                    review_total_plies: s.review_progress.1,
                    review_cursor: s.review_cursor.map(|i| i as i32).unwrap_or(-1),
                    total_plies: moves.len() as u32,
                    notice: s.notice.clone(),
                    xiangqi_board: Vec::new(),
                    xiangqi_seen_red: [0; 8],
                    xiangqi_seen_black: [0; 8],
                    xiangqi_moves: Vec::new(),
                    xiangqi_red_counts: (0, 0, 0),
                    xiangqi_black_counts: (0, 0, 0),
                    gomoku_board: viewed.board.to_vec(),
                    gomoku_winning_line: viewed.winning_line.clone(),
                    gomoku_forbidden_cells: forbidden,
                    gomoku_moves: moves,
                    gomoku_counts: counts,
                    first_win_rate: wr,
                    advantage_text: adv,
                    eval_depth: depth,
                    eval_nodes: nodes,
                    eval_elapsed_ms: ms,
                    eval_samples: 1,
                    candidates: cands,
                    principal_variation: pv,
                    win_rate_history: s.win_rate_history.clone(),
                    review_summary: s.latest_review.clone(),
                    active_room_id: String::new(),
                    active_room_channel: channel_id.to_string(),
                    your_role: if s.human_side >= 0 {
                        SeatRole::First
                    } else {
                        SeatRole::Second
                    },
                    first_player_name: if s.play_mode == PlayMode::SinglePlayer {
                        if s.human_side >= 0 {
                            self.local_display_name.clone()
                        } else {
                            format!("AI Lv.{}", s.ai_level)
                        }
                    } else {
                        "黑方".into()
                    },
                    second_player_name: if s.play_mode == PlayMode::SinglePlayer {
                        if s.human_side < 0 {
                            self.local_display_name.clone()
                        } else {
                            format!("AI Lv.{}", s.ai_level)
                        }
                    } else {
                        "白方".into()
                    },
                    spectator_count: 0,
                    pending_undo_from: 0,
                    pending_draw_from: 0,
                    channel_rooms: rooms,
                    your_turn_alert,
                }
            }
        }
    }

    pub fn format_chat_summary(&self, channel_id: &str) -> String {
        let snap = self.snapshot(channel_id);
        match snap.active_game {
            GameKind::Xiangqi => {
                let mode_str = match XiangqiMode::from_i32(snap.variant) {
                    XiangqiMode::Normal => "普通象棋",
                    XiangqiMode::SemiBlind => "半盲揭棋",
                    XiangqiMode::FullBlind => "全随机盲棋",
                };
                if !snap.active_room_id.is_empty() && !snap.is_over {
                    format!(
                        "⚔️ **弈界象棋 · {mode_str}** 联机房间 `{}`（{} vs {}，第 {} 步）— 切换到「对弈」页即可应战或实时观战！",
                        snap.active_room_id,
                        if snap.first_player_name.is_empty() { "待加入" } else { &snap.first_player_name },
                        if snap.second_player_name.is_empty() { "待加入" } else { &snap.second_player_name },
                        snap.total_plies
                    )
                } else {
                    let status = if snap.is_over {
                        format!(
                            "结果：{}（{}）",
                            match snap.winner {
                                1 => "红胜",
                                -1 => "黑胜",
                                _ => "和棋",
                            },
                            snap.reason
                        )
                    } else {
                        format!("进行中（第 {} 步）", snap.total_plies)
                    };
                    format!(
                        "♟️ **弈界象棋 · {mode_str}** 战报 — {} vs {} | {status} | 红方胜率 {:.0}%",
                        snap.first_player_name,
                        snap.second_player_name,
                        snap.first_win_rate * 100.0
                    )
                }
            }
            GameKind::Gomoku => {
                let rule_str = if snap.variant == 1 {
                    "专业禁手"
                } else {
                    "无禁手"
                };
                if !snap.active_room_id.is_empty() && !snap.is_over {
                    format!(
                        "⚔️ **五子棋 · {rule_str}** 联机房间 `{}`（{} vs {}，第 {} 手）— 切换到「对弈」页即可应战或实时观战！",
                        snap.active_room_id,
                        if snap.first_player_name.is_empty() { "待加入" } else { &snap.first_player_name },
                        if snap.second_player_name.is_empty() { "待加入" } else { &snap.second_player_name },
                        snap.total_plies
                    )
                } else {
                    let status = if snap.is_over {
                        format!(
                            "结果：{}（{}）",
                            match snap.winner {
                                1 => "黑胜",
                                -1 => "白胜",
                                _ => "和棋",
                            },
                            snap.reason
                        )
                    } else {
                        format!("进行中（第 {} 手）", snap.total_plies)
                    };
                    format!(
                        "⚫ **五子棋 · {rule_str}** 战报 — {} vs {} | {status} | 黑方胜率 {:.0}%",
                        snap.first_player_name,
                        snap.second_player_name,
                        snap.first_win_rate * 100.0
                    )
                }
            }
        }
    }

    pub fn build_xiangqi_think_options(level: i32, with_pv: bool) -> XiangqiThinkOptions {
        XiangqiThinkOptions {
            level,
            with_pv,
            pv_plies: 5,
            ..Default::default()
        }
    }

    pub fn build_gomoku_think_options(level: i32, with_pv: bool) -> GomokuThinkOptions {
        GomokuThinkOptions {
            level,
            with_pv,
            pv_plies: 5,
            ..Default::default()
        }
    }

    pub fn run_xiangqi_think(
        snap: &XiangqiSnapshot,
        level: i32,
        with_pv: bool,
        cancel: &CancelToken,
    ) -> XiangqiThinkResult {
        x_engine::think(snap, &Self::build_xiangqi_think_options(level, with_pv), cancel)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn mini_game_registry_has_xiangqi_and_gomoku() {
        let reg = MiniGameRegistry::new_default();
        let list = reg.list_descriptors();
        assert_eq!(list.len(), 2);
        assert!(reg.find("xiangqi").is_some());
        assert!(reg.find("gomoku").is_some());
    }

    #[test]
    fn xiangqi_all_three_modes_and_pimc_search_work() {
        let mut rng = StdRng::seed_from_u64(42);
        for mode in [XiangqiMode::Normal, XiangqiMode::SemiBlind, XiangqiMode::FullBlind] {
            let snap = x_rules::create_new_game(mode, &mut rng);
            let legal = x_rules::get_legal_moves(&snap.board, x_consts::RED, mode);
            assert!(legal.len() >= 30, "expected opening moves for {mode:?}");

            let cancel = CancelToken::new();
            let res = x_engine::think(
                &snap,
                &XiangqiThinkOptions {
                    level: 3,
                    time_ms: Some(150),
                    samples: Some(if mode == XiangqiMode::Normal { 1 } else { 3 }),
                    with_pv: true,
                    pv_plies: 4,
                    seed: Some(99),
                    ..Default::default()
                },
                &cancel,
            );
            assert!(res.best_move >= 0);
            assert!(!res.candidates.is_empty());
            assert!(!res.principal_variation.is_empty());
            // Apply best move and verify state advances cleanly
            let next = x_rules::apply_move_to_new_snapshot(&snap, res.best_move, None);
            assert_eq!(next.side_to_move, x_consts::BLACK);
            assert!(next.last_move.is_some());
        }
    }

    #[test]
    fn xiangqi_online_host_hides_truth_and_locks_assist() {
        let mut mgr = GamesManager::new(vec![1; 32], "Host".into());
        let pub_st = mgr.create_hosted_room(
            "general".into(),
            GameKind::Xiangqi,
            XiangqiMode::SemiBlind as i32,
            1,
            Vec::new(),
        );
        // Public state has board but NO truth field at all
        assert_eq!(pub_st.xiangqi_board.len(), 90);
        // Assist is strictly locked during active online game!
        assert!(!mgr.is_assist_allowed(GameKind::Xiangqi));

        let rid = pub_st.room_id.clone();
        {
            let room = mgr.hosted_rooms.get_mut(&rid).unwrap();
            let role = room.join_peer(vec![2; 32], "Guest".into(), "auto");
            assert_eq!(role, SeatRole::Second);
            // Guest cannot move on Red's turn
            assert!(room.apply_player_move(&vec![2; 32], 0, 9).is_err());
            // Host (Red) moves legal opening move
            let legal = match &room.state {
                HostedRoomState::Xiangqi { history } => {
                    x_rules::get_legal_moves(&history[0].board, x_consts::RED, XiangqiMode::SemiBlind)
                }
                _ => unreachable!(),
            };
            let mv = legal[0];
            assert!(
                room.apply_player_move(&vec![1; 32], x_rules::move_from(mv) as i32, x_rules::move_to(mv) as i32)
                    .is_ok()
            );
            // Resign unlocks post-game assist/review
            assert!(room.resign(&vec![2; 32]).is_ok());
        }
        assert!(mgr.is_assist_allowed(GameKind::Xiangqi));
    }

    #[test]
    fn gomoku_renju_overline_double_four_double_three_and_exact_five() {
        // 1. Overline (6 in a row) is forbidden for Black in Renju
        let mut b = vec![0i8; g_rules::BOARD_CELLS];
        // Place B B B _ B B at row 7, cols 4,5,6,(7),8,9
        for c in [4, 5, 6, 8, 9] {
            b[7 * 15 + c] = 1;
        }
        assert_eq!(
            g_rules::check_renju_forbidden(&mut b, 7 * 15 + 7),
            Some(g_rules::ForbiddenKind::Overline)
        );

        // 2. Exact 5 overrides double-three/double-four (always legal & wins!)
        let mut b5 = vec![0i8; g_rules::BOARD_CELLS];
        for c in [4, 5, 6, 7] {
            b5[7 * 15 + c] = 1;
        }
        for r in [5, 6] {
            b5[r * 15 + 8] = 1;
        }
        assert_eq!(g_rules::check_renju_forbidden(&mut b5, 7 * 15 + 8), None);

        // 3. Double-Three (三三) is forbidden for Black
        let mut b33 = vec![0i8; g_rules::BOARD_CELLS];
        // Horizontal open three forming at (7,7): stones at (7,8), (7,9)
        b33[7 * 15 + 8] = 1;
        b33[7 * 15 + 9] = 1;
        // Vertical open three forming at (7,7): stones at (8,7), (9,7)
        b33[8 * 15 + 7] = 1;
        b33[9 * 15 + 7] = 1;
        assert_eq!(
            g_rules::check_renju_forbidden(&mut b33, 7 * 15 + 7),
            Some(g_rules::ForbiddenKind::DoubleThree)
        );

        // 4. Double-Four (四四) is forbidden for Black
        let mut b44 = vec![0i8; g_rules::BOARD_CELLS];
        // Horizontal four forming at (7,7): (7,8),(7,9),(7,10)
        b44[7 * 15 + 8] = 1;
        b44[7 * 15 + 9] = 1;
        b44[7 * 15 + 10] = 1;
        // Vertical four forming at (7,7): (8,7),(9,7),(10,7)
        b44[8 * 15 + 7] = 1;
        b44[9 * 15 + 7] = 1;
        b44[10 * 15 + 7] = 1;
        assert_eq!(
            g_rules::check_renju_forbidden(&mut b44, 7 * 15 + 7),
            Some(g_rules::ForbiddenKind::DoubleFour)
        );
    }

    #[test]
    fn gomoku_ai_blocks_immediate_four_and_wins() {
        let mut snap = g_rules::create_new_game(GomokuRuleSet::Freestyle);
        // Black has a rush-4 at (7,4..=7) blocked on left by White (7,3); White MUST block (7,8)!
        snap.board[7 * 15 + 3] = -1;
        for c in [4, 5, 6, 7] {
            snap.board[7 * 15 + c] = 1;
        }
        snap.board[6 * 15 + 4] = -1;
        snap.board[6 * 15 + 5] = -1;
        snap.board[6 * 15 + 6] = -1;
        snap.side_to_move = g_rules::WHITE;

        let cancel = CancelToken::new();
        let res = crate::gomoku::engine::think(
            &snap,
            &GomokuThinkOptions {
                level: 5,
                time_ms: Some(200),
                jitter: Some(0),
                with_pv: true,
                ..Default::default()
            },
            &cancel,
        );
        assert_eq!(
            res.best_cell,
            (7 * 15 + 8) as i32,
            "AI should block immediate rush-4 at (7,8)"
        );
    }

    #[test]
    #[ignore]
    fn bench_engine_perf() {
        use rand::SeedableRng;
        let cancel = CancelToken::new();

        // 1. Xiangqi Normal fixed depth=5
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);
        let xq_norm = x_rules::create_new_game(XiangqiMode::Normal, &mut rng);
        let t0 = std::time::Instant::now();
        let r1 = x_engine::think(
            &xq_norm,
            &XiangqiThinkOptions {
                level: 8,
                max_depth: Some(5),
                time_ms: Some(15_000),
                samples: Some(1),
                jitter: Some(0),
                with_pv: true,
                seed: Some(12345),
                ..Default::default()
            },
            &cancel,
        );
        let e1 = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "BENCH_XQ_NORMAL_D5: nodes={} elapsed_ms={:.2} knps={:.1} depth={:.1}",
            r1.nodes,
            e1,
            (r1.nodes as f64) / e1.max(0.01),
            r1.average_depth
        );

        // 2. Xiangqi SemiBlind PIMC 16 worlds fixed depth=3
        let mut rng2 = rand::rngs::StdRng::seed_from_u64(99);
        let xq_semi = x_rules::create_new_game(XiangqiMode::SemiBlind, &mut rng2);
        let t1 = std::time::Instant::now();
        let r2 = x_engine::think(
            &xq_semi,
            &XiangqiThinkOptions {
                level: 10,
                max_depth: Some(3),
                time_ms: Some(15_000),
                samples: Some(16),
                jitter: Some(0),
                with_pv: false,
                seed: Some(54321),
                ..Default::default()
            },
            &cancel,
        );
        let e2 = t1.elapsed().as_secs_f64() * 1000.0;
        println!(
            "BENCH_XQ_SEMIBLIND_16W_D3: nodes={} elapsed_ms={:.2} knps={:.1} samples={}",
            r2.nodes,
            e2,
            (r2.nodes as f64) / e2.max(0.01),
            r2.samples_completed
        );

        // 3. Gomoku Renju fixed depth=4 on midgame position
        let mut gm = g_rules::create_new_game(GomokuRuleSet::RenjuForbidden);
        for &(r, c, s) in &[
            (7, 7, 1i8), (7, 8, -1), (8, 7, 1), (6, 7, -1),
            (8, 8, 1), (9, 9, -1), (6, 8, 1), (6, 6, -1),
            (8, 6, 1), (5, 7, -1), (7, 6, 1), (7, 5, -1),
        ] {
            gm.board[r * 15 + c] = s;
        }
        gm.side_to_move = g_rules::BLACK;
        let t2 = std::time::Instant::now();
        let r3 = crate::gomoku::engine::think(
            &gm,
            &GomokuThinkOptions {
                level: 6,
                max_depth: Some(4),
                time_ms: Some(15_000),
                jitter: Some(0),
                with_pv: true,
                seed: Some(777),
                ..Default::default()
            },
            &cancel,
        );
        let e3 = t2.elapsed().as_secs_f64() * 1000.0;
        println!(
            "BENCH_GOMOKU_RENJU_D4: nodes={} elapsed_ms={:.2} knps={:.1} depth={:.1}",
            r3.nodes,
            e3,
            (r3.nodes as f64) / e3.max(0.01),
            r3.depth
        );
    }
}
