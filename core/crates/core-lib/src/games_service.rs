use std::time::{SystemTime, UNIX_EPOCH};

use wireloom_crypto::NodeId;
use wireloom_games::gomoku::engine as g_engine;
use wireloom_games::gomoku::rules as g_rules;
use wireloom_games::manager::{
    GamesManager, GomokuSavePayload, OnlineRoomSummary, PublicOnlineRoomState, SeatInfo,
    UnifiedGameSnapshot,
};
use wireloom_games::xiangqi::engine as x_engine;
use wireloom_games::xiangqi::models::{
    GameAnalysisSummary, XiangqiMode, XiangqiMoveRecord, XiangqiSavePayload, XiangqiThinkOptions,
};
use wireloom_games::xiangqi::rules as x_rules;
use wireloom_games::{CancelToken, GameKind, PlayMode, SeatRole};
use wireloom_proto::ipc::v1::{self as ipc, event};
use wireloom_proto::wire::v1 as wire;
use wireloom_store::StoredGameSaveSummary;

use crate::{CoreError, WireLoomCore};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn node_id_from_bytes(b: &[u8]) -> Option<NodeId> {
    if b.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(b);
        Some(NodeId(arr))
    } else {
        None
    }
}

pub fn save_summary_to_proto(s: StoredGameSaveSummary) -> ipc::GameSaveSummary {
    ipc::GameSaveSummary {
        id: s.id,
        game_id: s.game_id,
        title: s.title,
        variant: s.variant,
        ai_level: s.ai_level,
        move_count: s.move_count,
        is_over: s.is_over,
        winner: s.winner,
        reason: s.reason,
        saved_at_ms: s.saved_at_ms,
    }
}

fn review_to_proto(r: GameAnalysisSummary) -> ipc::GameReviewSummaryProto {
    ipc::GameReviewSummaryProto {
        total_plies: r.total_plies,
        accuracy_percent: r.accuracy_percent,
        good_count: r.good_count,
        ok_count: r.ok_count,
        inaccuracy_count: r.inaccuracy_count,
        blunder_count: r.blunder_count,
        first_win_rate_curve: r.first_win_rate_curve,
        plies: r
            .plies
            .into_iter()
            .map(|p| ipc::GameMoveGradeProto {
                ply_index: p.ply_index,
                side: p.side,
                from_sq: p.from,
                to_sq: p.to,
                move_label: p.move_label,
                delta: p.delta,
                grade: p.grade as i32,
                best_score: p.best_score,
                chosen_score: p.chosen_score,
                first_win_rate: p.first_win_rate,
                best_from_sq: p.best_from,
                best_to_sq: p.best_to,
                best_move_label: p.best_move_label,
            })
            .collect(),
    }
}

fn room_summary_to_proto(r: OnlineRoomSummary) -> ipc::GameRoomSummaryProto {
    ipc::GameRoomSummaryProto {
        room_id: r.room_id,
        channel_id: r.channel_id,
        game_id: r.game_kind.as_id().to_string(),
        variant: r.variant,
        host_node_id: r.host_node_id,
        host_name: r.host_name,
        target_node_id: r.target_node_id,
        first_player_name: r.first_player_name,
        first_player_node_id: r.first_player_node_id,
        second_player_name: r.second_player_name,
        second_player_node_id: r.second_player_node_id,
        spectator_count: r.spectator_count,
        move_count: r.move_count,
        is_over: r.is_over,
        side_to_move: r.side_to_move,
        status_text: r.status_text,
        your_role: match r.your_role {
            SeatRole::Spectator => 0,
            SeatRole::First => 1,
            SeatRole::Second => 2,
        },
    }
}

pub fn unified_to_proto(
    snap: UnifiedGameSnapshot,
    saves: Vec<ipc::GameSaveSummary>,
) -> ipc::GameStateSnapshot {
    ipc::GameStateSnapshot {
        active_game: snap.active_game.as_id().to_string(),
        play_mode: match snap.play_mode {
            PlayMode::SinglePlayer => 0,
            PlayMode::LocalTwoPlayer => 1,
            PlayMode::OnlineChannel => 2,
        },
        variant: snap.variant,
        human_side: snap.human_side,
        ai_level: snap.ai_level,
        assist_level: snap.assist_level,
        auto_assist: snap.auto_assist,
        assist_allowed: snap.assist_allowed,
        flipped: snap.flipped,
        side_to_move: snap.side_to_move,
        is_over: snap.is_over,
        winner: snap.winner,
        reason: snap.reason,
        in_check: snap.in_check,
        self_exposed: snap.self_exposed,
        thinking: snap.thinking,
        assist_thinking: snap.assist_thinking,
        review_running: snap.review_running,
        review_done_plies: snap.review_done_plies,
        review_total_plies: snap.review_total_plies,
        review_cursor: snap.review_cursor,
        total_plies: snap.total_plies,
        notice: snap.notice,
        xiangqi_board: snap.xiangqi_board.into_iter().map(|b| b as i32).collect(),
        xiangqi_seen_red: snap.xiangqi_seen_red.to_vec(),
        xiangqi_seen_black: snap.xiangqi_seen_black.to_vec(),
        xiangqi_moves: snap
            .xiangqi_moves
            .into_iter()
            .map(|m| ipc::XiangqiMoveProto {
                from_sq: m.from,
                to_sq: m.to,
                side: m.side,
                was_hidden: m.was_hidden,
                slot_type: m.slot_type,
                revealed_type: m.revealed_type,
                revealed_side: m.revealed_side,
                converted: m.converted,
                captured_side: m.captured_side,
                captured_hidden: m.captured_hidden,
                captured_slot: m.captured_slot,
                captured_type: m.captured_type,
                piece_name: m.piece_name,
                chinese_notation: m.chinese_notation,
                coord_notation: m.coord_notation,
                captured_name: m.captured_name,
            })
            .collect(),
        xiangqi_red_hidden: snap.xiangqi_red_counts.0,
        xiangqi_red_revealed: snap.xiangqi_red_counts.1,
        xiangqi_black_hidden: snap.xiangqi_black_counts.0,
        xiangqi_black_revealed: snap.xiangqi_black_counts.1,
        gomoku_board: snap.gomoku_board.into_iter().map(|b| b as i32).collect(),
        gomoku_winning_line: snap.gomoku_winning_line,
        gomoku_forbidden_cells: snap.gomoku_forbidden_cells,
        gomoku_moves: snap
            .gomoku_moves
            .into_iter()
            .map(|m| ipc::GomokuMoveProto {
                cell: m.cell,
                side: m.side,
                coord: m.coord,
                ply: m.ply,
            })
            .collect(),
        gomoku_black_count: snap.gomoku_counts.0,
        gomoku_white_count: snap.gomoku_counts.1,
        first_win_rate: snap.first_win_rate,
        advantage_text: snap.advantage_text,
        eval_depth: snap.eval_depth,
        eval_nodes: snap.eval_nodes,
        eval_elapsed_ms: snap.eval_elapsed_ms,
        eval_samples: snap.eval_samples,
        candidates: snap
            .candidates
            .into_iter()
            .map(|c| ipc::GameCandidateProto {
                from_sq: c.from,
                to_sq: c.to,
                score: c.score,
                win_rate: c.win_rate,
                label: c.label,
                coord: c.coord,
            })
            .collect(),
        principal_variation: snap
            .principal_variation
            .into_iter()
            .map(|p| ipc::GamePvStepProto {
                side: p.side,
                from_sq: p.from,
                to_sq: p.to,
                label: p.label,
                coord: p.coord,
                capture_label: p.capture_label,
                is_check: p.is_check,
            })
            .collect(),
        win_rate_history: snap.win_rate_history,
        review_summary: snap.review_summary.map(review_to_proto),
        active_room_id: snap.active_room_id,
        active_room_channel: snap.active_room_channel,
        your_role: match snap.your_role {
            SeatRole::Spectator => 0,
            SeatRole::First => 1,
            SeatRole::Second => 2,
        },
        first_player_name: snap.first_player_name,
        second_player_name: snap.second_player_name,
        spectator_count: snap.spectator_count,
        pending_undo_from: snap.pending_undo_from,
        pending_draw_from: snap.pending_draw_from,
        channel_rooms: snap
            .channel_rooms
            .into_iter()
            .map(room_summary_to_proto)
            .collect(),
        your_turn_alert: snap.your_turn_alert,
        saves,
    }
}

fn public_room_to_wire(r: &PublicOnlineRoomState) -> wire::GameWirePublicRoom {
    wire::GameWirePublicRoom {
        room_id: r.room_id.clone(),
        channel_id: r.channel_id.clone(),
        game_id: r.game_kind.as_id().to_string(),
        variant: r.variant,
        host_node_id: r.host_node_id.clone(),
        host_name: r.host_name.clone(),
        target_node_id: r.target_node_id.clone(),
        first_seat: r.first_seat.as_ref().map(|s| wire::GameWireSeat {
            node_id: s.node_id.clone(),
            display_name: s.display_name.clone(),
            online: s.online,
        }),
        second_seat: r.second_seat.as_ref().map(|s| wire::GameWireSeat {
            node_id: s.node_id.clone(),
            display_name: s.display_name.clone(),
            online: s.online,
        }),
        spectator_count: r.spectator_count,
        side_to_move: r.side_to_move,
        is_over: r.is_over,
        winner: r.winner,
        reason: r.reason.clone(),
        pending_undo_from: r.pending_undo_from,
        pending_draw_from: r.pending_draw_from,
        notice: r.notice.clone(),
        xiangqi_board: r.xiangqi_board.iter().map(|&b| b as i32).collect(),
        xiangqi_seen_red: r.xiangqi_seen_red.to_vec(),
        xiangqi_seen_black: r.xiangqi_seen_black.to_vec(),
        xiangqi_in_check: r.xiangqi_in_check,
        xiangqi_self_exposed: r.xiangqi_self_exposed,
        xiangqi_moves: r
            .xiangqi_moves
            .iter()
            .map(|m| wire::GameWireXiangqiMove {
                from_sq: m.from,
                to_sq: m.to,
                side: m.side,
                was_hidden: m.was_hidden,
                slot_type: m.slot_type,
                revealed_type: m.revealed_type,
                revealed_side: m.revealed_side,
                converted: m.converted,
                captured_side: m.captured_side,
                captured_hidden: m.captured_hidden,
                captured_slot: m.captured_slot,
                captured_type: m.captured_type,
                piece_name: m.piece_name.clone(),
                chinese_notation: m.chinese_notation.clone(),
                coord_notation: m.coord_notation.clone(),
                captured_name: m.captured_name.clone(),
            })
            .collect(),
        gomoku_board: r.gomoku_board.iter().map(|&b| b as i32).collect(),
        gomoku_winning_line: r.gomoku_winning_line.clone(),
        gomoku_moves: r
            .gomoku_moves
            .iter()
            .map(|m| wire::GameWireGomokuMove {
                cell: m.cell,
                side: m.side,
                coord: m.coord.clone(),
                ply: m.ply,
            })
            .collect(),
    }
}

fn wire_to_public_room(w: wire::GameWirePublicRoom) -> PublicOnlineRoomState {
    let mut seen_red = [0i32; 8];
    for (i, &v) in w.xiangqi_seen_red.iter().take(8).enumerate() {
        seen_red[i] = v;
    }
    let mut seen_black = [0i32; 8];
    for (i, &v) in w.xiangqi_seen_black.iter().take(8).enumerate() {
        seen_black[i] = v;
    }
    PublicOnlineRoomState {
        room_id: w.room_id,
        channel_id: w.channel_id,
        game_kind: GameKind::from_id(&w.game_id).unwrap_or(GameKind::Xiangqi),
        variant: w.variant,
        host_node_id: w.host_node_id,
        host_name: w.host_name,
        target_node_id: w.target_node_id,
        first_seat: w.first_seat.map(|s| SeatInfo {
            node_id: s.node_id,
            display_name: s.display_name,
            online: s.online,
        }),
        second_seat: w.second_seat.map(|s| SeatInfo {
            node_id: s.node_id,
            display_name: s.display_name,
            online: s.online,
        }),
        spectator_count: w.spectator_count,
        side_to_move: w.side_to_move,
        is_over: w.is_over,
        winner: w.winner,
        reason: w.reason,
        pending_undo_from: w.pending_undo_from,
        pending_draw_from: w.pending_draw_from,
        notice: w.notice,
        xiangqi_board: w.xiangqi_board.into_iter().map(|b| b as i8).collect(),
        xiangqi_seen_red: seen_red,
        xiangqi_seen_black: seen_black,
        xiangqi_in_check: w.xiangqi_in_check,
        xiangqi_self_exposed: w.xiangqi_self_exposed,
        xiangqi_moves: w
            .xiangqi_moves
            .into_iter()
            .map(|m| XiangqiMoveRecord {
                from: m.from_sq,
                to: m.to_sq,
                side: m.side,
                was_hidden: m.was_hidden,
                slot_type: m.slot_type,
                revealed_type: m.revealed_type,
                revealed_side: m.revealed_side,
                converted: m.converted,
                captured_side: m.captured_side,
                captured_hidden: m.captured_hidden,
                captured_slot: m.captured_slot,
                captured_type: m.captured_type,
                piece_name: m.piece_name,
                chinese_notation: m.chinese_notation,
                coord_notation: m.coord_notation,
                captured_name: m.captured_name,
            })
            .collect(),
        gomoku_board: w.gomoku_board.into_iter().map(|b| b as i8).collect(),
        gomoku_winning_line: w.gomoku_winning_line,
        gomoku_moves: w
            .gomoku_moves
            .into_iter()
            .map(|m| g_rules::GomokuMoveRecord {
                cell: m.cell,
                side: m.side,
                coord: m.coord,
                ply: m.ply,
            })
            .collect(),
    }
}

impl WireLoomCore {
    pub(crate) fn build_game_snapshot_proto(&self, channel_id: &str) -> ipc::GameStateSnapshot {
        let (snap, game_id) = {
            let mgr = self.games.lock().expect("games lock");
            let g = mgr.active_game.as_id().to_string();
            (mgr.snapshot(channel_id), g)
        };
        let saves = self
            .store
            .list_game_saves(&game_id)
            .unwrap_or_default()
            .into_iter()
            .map(save_summary_to_proto)
            .collect();
        unified_to_proto(snap, saves)
    }

    pub(crate) fn emit_game_state(&self, channel_id: &str) {
        let state = self.build_game_snapshot_proto(channel_id);
        self.emit_event(event::Payload::GameStateChanged(ipc::GameStateChanged {
            state: Some(state),
        }));
    }

    /// Broadcasts all locally hosted rooms to a newly connected peer so they can join or spectate.
    pub(crate) async fn sync_hosted_rooms_to_peer(&self, peer_id: NodeId) {
        let packets: Vec<wire::GameWirePacket> = {
            let mgr = self.games.lock().expect("games lock");
            mgr.hosted_rooms
                .values()
                .map(|r| wire::GameWirePacket {
                    action: "room_state".into(),
                    room_id: r.room_id.clone(),
                    sender_display_name: mgr.local_display_name.clone(),
                    desired_role: String::new(),
                    from_sq: 0,
                    to_sq: 0,
                    accept: false,
                    public_room: Some(public_room_to_wire(&r.to_public_state())),
                })
                .collect()
        };
        for pkt in packets {
            let _ = self.mesh.send_game_wire(peer_id, pkt).await;
        }
    }

    /// Handles incoming authoritative P2P `GameWirePacket` over QUIC control stream.
    pub(crate) async fn handle_game_wire(&self, peer_id: NodeId, pkt: wire::GameWirePacket) {
        let mut broadcast_update: Option<wire::GameWirePacket> = None;
        let mut emit_channel = String::new();

        match pkt.action.as_str() {
            "room_state" => {
                if let Some(pub_w) = pkt.public_room {
                    let pub_r = wire_to_public_room(pub_w);
                    emit_channel = pub_r.channel_id.clone();
                    let mut mgr = self.games.lock().expect("games lock");
                    mgr.upsert_remote_room(pub_r);
                }
            }
            "room_closed" => {
                let mut mgr = self.games.lock().expect("games lock");
                mgr.remove_remote_room(&pkt.room_id);
            }
            "join" | "leave" | "move" | "request_undo" | "respond_undo" | "request_draw"
            | "respond_draw" | "resign" => {
                let mut mgr = self.games.lock().expect("games lock");
                let local_name = mgr.local_display_name.clone();
                if let Some(room) = mgr.hosted_rooms.get_mut(&pkt.room_id) {
                    let peer_name = if pkt.sender_display_name.trim().is_empty() {
                        "好友".into()
                    } else {
                        pkt.sender_display_name.clone()
                    };
                    let peer_bytes = peer_id.as_bytes();
                    match pkt.action.as_str() {
                        "join" => {
                            room.join_peer(peer_bytes.to_vec(), peer_name, &pkt.desired_role);
                        }
                        "leave" => {
                            room.leave_peer(peer_bytes);
                        }
                        "move" => {
                            if let Err(err) = room.apply_player_move(peer_bytes, pkt.from_sq, pkt.to_sq) {
                                room.notice = err;
                            }
                        }
                        "request_undo" => {
                            let _ = room.request_undo(peer_bytes);
                        }
                        "respond_undo" => {
                            let _ = room.respond_undo(peer_bytes, pkt.accept);
                        }
                        "request_draw" => {
                            let _ = room.request_draw(peer_bytes);
                        }
                        "respond_draw" => {
                            let _ = room.respond_draw(peer_bytes, pkt.accept);
                        }
                        "resign" => {
                            let _ = room.resign(peer_bytes);
                        }
                        _ => {}
                    }
                    let pub_st = room.to_public_state();
                    emit_channel = pub_st.channel_id.clone();
                    broadcast_update = Some(wire::GameWirePacket {
                        action: "room_state".into(),
                        room_id: pub_st.room_id.clone(),
                        sender_display_name: local_name,
                        desired_role: String::new(),
                        from_sq: 0,
                        to_sq: 0,
                        accept: false,
                        public_room: Some(public_room_to_wire(&pub_st)),
                    });
                }
            }
            _ => {}
        }

        if let Some(pkt_out) = broadcast_update {
            self.mesh.broadcast_game_wire(pkt_out).await;
        }
        self.emit_game_state(&emit_channel);
    }

    fn spawn_ai_turn_if_needed(&self, game: GameKind, channel_id: String) {
        match game {
            GameKind::Xiangqi => {
                let task_spec = {
                    let mut mgr = self.games.lock().expect("games lock");
                    let s = &mut mgr.xiangqi;
                    if s.play_mode != PlayMode::SinglePlayer || s.review_cursor.is_some() {
                        return;
                    }
                    let cur = s.current().clone();
                    if cur.is_over || cur.side_to_move == s.human_side {
                        return;
                    }
                    s.ai_cancel.cancel();
                    s.ai_cancel = CancelToken::new();
                    s.thinking = true;
                    s.generation = s.generation.wrapping_add(1);
                    (cur, s.ai_level, s.ai_cancel.clone(), s.generation)
                };

                let core = self.clone();
                let ch = channel_id.clone();
                tokio::spawn(async move {
                    let (snap, level, cancel, gen_tok) = task_spec;
                    let res = tokio::task::spawn_blocking(move || {
                        GamesManager::run_xiangqi_think(&snap, level, false, &cancel)
                    })
                    .await;

                    let trigger_assist = {
                        let mut mgr = core.games.lock().expect("games lock");
                        let s = &mut mgr.xiangqi;
                        if s.generation != gen_tok {
                            return;
                        }
                        s.thinking = false;
                        if let Ok(r) = res
                            && !r.no_moves
                            && r.best_move >= 0
                        {
                            let next = x_rules::apply_move_to_new_snapshot(
                                s.current(),
                                r.best_move,
                                Some(&s.history),
                            );
                            s.history.push(next);
                            s.win_rate_history.push(r.red_win_rate.clamp(0.02, 0.98));
                            s.latest_assist = None;
                            s.latest_review = None;
                            s.auto_assist && !s.current().is_over
                        } else {
                            false
                        }
                    };
                    core.emit_game_state(&ch);
                    if trigger_assist {
                        core.spawn_assist(GameKind::Xiangqi, ch);
                    }
                });
            }
            GameKind::Gomoku => {
                let task_spec = {
                    let mut mgr = self.games.lock().expect("games lock");
                    let s = &mut mgr.gomoku;
                    if s.play_mode != PlayMode::SinglePlayer || s.review_cursor.is_some() {
                        return;
                    }
                    let cur = s.current().clone();
                    if cur.is_over || cur.side_to_move == s.human_side {
                        return;
                    }
                    s.ai_cancel.cancel();
                    s.ai_cancel = CancelToken::new();
                    s.thinking = true;
                    s.generation = s.generation.wrapping_add(1);
                    (cur, s.ai_level, s.ai_cancel.clone(), s.generation)
                };

                let core = self.clone();
                let ch = channel_id.clone();
                tokio::spawn(async move {
                    let (snap, level, cancel, gen_tok) = task_spec;
                    let res = tokio::task::spawn_blocking(move || {
                        g_engine::think(
                            &snap,
                            &GamesManager::build_gomoku_think_options(level, false),
                            &cancel,
                        )
                    })
                    .await;

                    let trigger_assist = {
                        let mut mgr = core.games.lock().expect("games lock");
                        let s = &mut mgr.gomoku;
                        if s.generation != gen_tok {
                            return;
                        }
                        s.thinking = false;
                        if let Ok(r) = res
                            && !r.no_moves
                            && r.best_cell >= 0
                            && let Ok(next) = g_rules::apply_move_to_new_snapshot(
                                s.current(),
                                r.best_cell as usize,
                            )
                        {
                            s.history.push(next);
                            s.win_rate_history.push(r.black_win_rate.clamp(0.02, 0.98));
                            s.latest_assist = None;
                            s.latest_review = None;
                            s.auto_assist && !s.current().is_over
                        } else {
                            false
                        }
                    };
                    core.emit_game_state(&ch);
                    if trigger_assist {
                        core.spawn_assist(GameKind::Gomoku, ch);
                    }
                });
            }
        }
    }

    fn spawn_assist(&self, game: GameKind, channel_id: String) {
        match game {
            GameKind::Xiangqi => {
                let task_spec = {
                    let mut mgr = self.games.lock().expect("games lock");
                    if !mgr.is_assist_allowed(GameKind::Xiangqi) {
                        mgr.xiangqi.notice = "联机对战进行中已强制禁用 AI 辅助（防作弊）".into();
                        return;
                    }
                    let s = &mut mgr.xiangqi;
                    let viewed = s.viewed().clone();
                    if viewed.is_over {
                        return;
                    }
                    s.assist_cancel.cancel();
                    s.assist_cancel = CancelToken::new();
                    s.assist_thinking = true;
                    let assist_lv = x_rules::get_assist_level(s.ai_level);
                    let gen_tok = s.generation;
                    (viewed, assist_lv, s.assist_cancel.clone(), gen_tok)
                };
                self.emit_game_state(&channel_id);
                let core = self.clone();
                tokio::spawn(async move {
                    let (snap, level, cancel, gen_tok) = task_spec;
                    let cancel_bg = cancel.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        x_engine::think(
                            &snap,
                            &XiangqiThinkOptions {
                                level,
                                with_pv: true,
                                pv_plies: 5,
                                ..Default::default()
                            },
                            &cancel_bg,
                        )
                    })
                    .await;
                    {
                        let mut mgr = core.games.lock().expect("games lock");
                        let s = &mut mgr.xiangqi;
                        if s.generation != gen_tok || cancel.is_cancelled() {
                            return;
                        }
                        s.assist_thinking = false;
                        if let Ok(r) = res {
                            s.latest_assist = Some(r);
                        }
                    }
                    core.emit_game_state(&channel_id);
                });
            }
            GameKind::Gomoku => {
                let task_spec = {
                    let mut mgr = self.games.lock().expect("games lock");
                    if !mgr.is_assist_allowed(GameKind::Gomoku) {
                        mgr.gomoku.notice = "联机对战进行中已强制禁用 AI 辅助（防作弊）".into();
                        return;
                    }
                    let s = &mut mgr.gomoku;
                    let viewed = s.viewed().clone();
                    if viewed.is_over {
                        return;
                    }
                    s.assist_cancel.cancel();
                    s.assist_cancel = CancelToken::new();
                    s.assist_thinking = true;
                    let assist_lv = (s.ai_level + 1).clamp(2, 11);
                    let gen_tok = s.generation;
                    (viewed, assist_lv, s.assist_cancel.clone(), gen_tok)
                };
                self.emit_game_state(&channel_id);
                let core = self.clone();
                tokio::spawn(async move {
                    let (snap, level, cancel, gen_tok) = task_spec;
                    let cancel_bg = cancel.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        g_engine::think(
                            &snap,
                            &GamesManager::build_gomoku_think_options(level, true),
                            &cancel_bg,
                        )
                    })
                    .await;
                    {
                        let mut mgr = core.games.lock().expect("games lock");
                        let s = &mut mgr.gomoku;
                        if s.generation != gen_tok || cancel.is_cancelled() {
                            return;
                        }
                        s.assist_thinking = false;
                        if let Ok(r) = res {
                            s.latest_assist = Some(r);
                        }
                    }
                    core.emit_game_state(&channel_id);
                });
            }
        }
    }

    fn spawn_review(&self, game: GameKind, channel_id: String) {
        match game {
            GameKind::Xiangqi => {
                let task_spec = {
                    let mut mgr = self.games.lock().expect("games lock");
                    if !mgr.is_assist_allowed(GameKind::Xiangqi) {
                        mgr.xiangqi.notice = "联机对局结束后方可开启整局复盘分析".into();
                        return;
                    }
                    let s = &mut mgr.xiangqi;
                    if s.history.len() <= 1 {
                        s.notice = "尚无足够着法可供复盘".into();
                        return;
                    }
                    s.review_cancel.cancel();
                    s.review_cancel = CancelToken::new();
                    s.review_running = true;
                    let total = (s.history.len() - 1) as u32;
                    s.review_progress = (0, total);
                    (
                        s.history.clone(),
                        x_rules::get_assist_level(s.ai_level).min(7),
                        s.review_cancel.clone(),
                        s.generation,
                    )
                };
                self.emit_game_state(&channel_id);
                let core = self.clone();
                tokio::spawn(async move {
                    let (hist, level, cancel, gen_tok) = task_spec;
                    let core_prog = core.clone();
                    let ch_prog = channel_id.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        x_engine::analyze_game(&hist, level, &cancel, |done, total| {
                            {
                                let mut mgr = core_prog.games.lock().expect("games lock");
                                if mgr.xiangqi.generation == gen_tok {
                                    mgr.xiangqi.review_progress = (done as u32, total as u32);
                                }
                            }
                            if done == total || done % 3 == 0 {
                                core_prog.emit_game_state(&ch_prog);
                            }
                        })
                    })
                    .await;
                    {
                        let mut mgr = core.games.lock().expect("games lock");
                        let s = &mut mgr.xiangqi;
                        if s.generation != gen_tok {
                            return;
                        }
                        s.review_running = false;
                        if let Ok(Some(summary)) = res {
                            s.win_rate_history = summary.first_win_rate_curve.clone();
                            s.latest_review = Some(summary);
                        }
                    }
                    core.emit_game_state(&channel_id);
                });
            }
            GameKind::Gomoku => {
                let task_spec = {
                    let mut mgr = self.games.lock().expect("games lock");
                    if !mgr.is_assist_allowed(GameKind::Gomoku) {
                        mgr.gomoku.notice = "联机对局结束后方可开启整局复盘分析".into();
                        return;
                    }
                    let s = &mut mgr.gomoku;
                    if s.history.len() <= 1 {
                        s.notice = "尚无足够着法可供复盘".into();
                        return;
                    }
                    s.review_cancel.cancel();
                    s.review_cancel = CancelToken::new();
                    s.review_running = true;
                    let total = (s.history.len() - 1) as u32;
                    s.review_progress = (0, total);
                    (
                        s.history.clone(),
                        (s.ai_level + 1).clamp(3, 6),
                        s.review_cancel.clone(),
                        s.generation,
                    )
                };
                self.emit_game_state(&channel_id);
                let core = self.clone();
                tokio::spawn(async move {
                    let (hist, level, cancel, gen_tok) = task_spec;
                    let core_prog = core.clone();
                    let ch_prog = channel_id.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        g_engine::analyze_game(&hist, level, &cancel, |done, total| {
                            {
                                let mut mgr = core_prog.games.lock().expect("games lock");
                                if mgr.gomoku.generation == gen_tok {
                                    mgr.gomoku.review_progress = (done as u32, total as u32);
                                }
                            }
                            if done == total || done % 3 == 0 {
                                core_prog.emit_game_state(&ch_prog);
                            }
                        })
                    })
                    .await;
                    {
                        let mut mgr = core.games.lock().expect("games lock");
                        let s = &mut mgr.gomoku;
                        if s.generation != gen_tok {
                            return;
                        }
                        s.review_running = false;
                        if let Ok(Some(summary)) = res {
                            s.win_rate_history = summary.first_win_rate_curve.clone();
                            s.latest_review = Some(summary);
                        }
                    }
                    core.emit_game_state(&channel_id);
                });
            }
        }
    }

    /// Unified IPC RPC handler for `GameActionRequest`.
    pub async fn game_action(
        &self,
        req: ipc::GameActionRequest,
    ) -> Result<ipc::GameActionResponse, CoreError> {
        let ch = if req.channel_id.trim().is_empty() {
            "general".to_string()
        } else {
            req.channel_id.clone()
        };

        // Keep GamesManager identity synchronized with latest display name
        if let Ok(ls) = self.store.load_local_state() {
            let mut mgr = self.games.lock().expect("games lock");
            mgr.update_identity(ls.identity.node_id().to_vec(), ls.display_name);
        }

        let mut ok = true;
        let mut message = String::new();
        let mut spawn_ai_for: Option<GameKind> = None;
        let mut spawn_assist_for: Option<GameKind> = None;
        let mut spawn_review_for: Option<GameKind> = None;
        let mut wire_broadcast: Option<wire::GameWirePacket> = None;
        let mut wire_unicast: Option<(NodeId, wire::GameWirePacket)> = None;
        let mut chat_post_body: Option<String> = None;

        match req.action.as_str() {
            "get_state" | "list_saves" => {}
            "select_game" => {
                if let Some(g) = GameKind::from_id(&req.game_id) {
                    let mut mgr = self.games.lock().expect("games lock");
                    mgr.active_game = g;
                }
            }
            "set_mode" => {
                let pm = match req.int_arg {
                    1 => PlayMode::LocalTwoPlayer,
                    2 => PlayMode::OnlineChannel,
                    _ => PlayMode::SinglePlayer,
                };
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                match g {
                    GameKind::Xiangqi => {
                        mgr.xiangqi.cancel_all_tasks();
                        mgr.xiangqi.play_mode = pm;
                        if pm == PlayMode::OnlineChannel {
                            mgr.xiangqi.auto_assist = false;
                            mgr.xiangqi.latest_assist = None;
                        } else {
                            mgr.xiangqi.active_room_id = None;
                        }
                    }
                    GameKind::Gomoku => {
                        mgr.gomoku.cancel_all_tasks();
                        mgr.gomoku.play_mode = pm;
                        if pm == PlayMode::OnlineChannel {
                            mgr.gomoku.auto_assist = false;
                            mgr.gomoku.latest_assist = None;
                        } else {
                            mgr.gomoku.active_room_id = None;
                        }
                    }
                }
                if pm == PlayMode::SinglePlayer {
                    spawn_ai_for = Some(g);
                }
            }
            "set_variant" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                let mut rng = rand::thread_rng();
                match g {
                    GameKind::Xiangqi => {
                        let m = XiangqiMode::from_i32(req.int_arg);
                        mgr.xiangqi.cancel_all_tasks();
                        mgr.xiangqi.mode = m;
                        if mgr.xiangqi.play_mode != PlayMode::OnlineChannel {
                            mgr.xiangqi.history = vec![x_rules::create_new_game(m, &mut rng)];
                            mgr.xiangqi.win_rate_history = vec![0.5];
                            mgr.xiangqi.latest_assist = None;
                            mgr.xiangqi.latest_review = None;
                            mgr.xiangqi.review_cursor = None;
                            mgr.xiangqi.notice.clear();
                            if mgr.xiangqi.play_mode == PlayMode::SinglePlayer {
                                spawn_ai_for = Some(GameKind::Xiangqi);
                            }
                        }
                    }
                    GameKind::Gomoku => {
                        let rules = g_rules::GomokuRuleSet::from_i32(req.int_arg);
                        mgr.gomoku.cancel_all_tasks();
                        mgr.gomoku.rules = rules;
                        if mgr.gomoku.play_mode != PlayMode::OnlineChannel {
                            mgr.gomoku.history = vec![g_rules::create_new_game(rules)];
                            mgr.gomoku.win_rate_history = vec![0.5];
                            mgr.gomoku.latest_assist = None;
                            mgr.gomoku.latest_review = None;
                            mgr.gomoku.review_cursor = None;
                            mgr.gomoku.notice.clear();
                            if mgr.gomoku.play_mode == PlayMode::SinglePlayer {
                                spawn_ai_for = Some(GameKind::Gomoku);
                            }
                        }
                    }
                }
            }
            "set_human_side" => {
                let side = if req.int_arg < 0 { -1 } else { 1 };
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                match g {
                    GameKind::Xiangqi => {
                        mgr.xiangqi.cancel_all_tasks();
                        mgr.xiangqi.human_side = side;
                        mgr.xiangqi.flipped = side < 0;
                        if mgr.xiangqi.play_mode == PlayMode::SinglePlayer {
                            spawn_ai_for = Some(GameKind::Xiangqi);
                        }
                    }
                    GameKind::Gomoku => {
                        mgr.gomoku.cancel_all_tasks();
                        mgr.gomoku.human_side = side;
                        if mgr.gomoku.play_mode == PlayMode::SinglePlayer {
                            spawn_ai_for = Some(GameKind::Gomoku);
                        }
                    }
                }
            }
            "set_ai_level" => {
                let lv = req.int_arg.clamp(1, 10);
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                match g {
                    GameKind::Xiangqi => mgr.xiangqi.ai_level = lv,
                    GameKind::Gomoku => mgr.gomoku.ai_level = lv,
                }
            }
            "set_auto_assist" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                if req.bool_arg && !mgr.is_assist_allowed(g) {
                    ok = false;
                    message = "联机对战进行中已强制禁用 AI 辅助（防作弊）".into();
                } else {
                    match g {
                        GameKind::Xiangqi => {
                            mgr.xiangqi.auto_assist = req.bool_arg;
                            if !req.bool_arg {
                                mgr.xiangqi.assist_cancel.cancel();
                                mgr.xiangqi.assist_thinking = false;
                            } else {
                                spawn_assist_for = Some(GameKind::Xiangqi);
                            }
                        }
                        GameKind::Gomoku => {
                            mgr.gomoku.auto_assist = req.bool_arg;
                            if !req.bool_arg {
                                mgr.gomoku.assist_cancel.cancel();
                                mgr.gomoku.assist_thinking = false;
                            } else {
                                spawn_assist_for = Some(GameKind::Gomoku);
                            }
                        }
                    }
                }
            }
            "new_game" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                let mut rng = rand::thread_rng();
                match g {
                    GameKind::Xiangqi => {
                        mgr.xiangqi.cancel_all_tasks();
                        if mgr.xiangqi.play_mode == PlayMode::OnlineChannel {
                            mgr.xiangqi.play_mode = PlayMode::SinglePlayer;
                            mgr.xiangqi.active_room_id = None;
                        }
                        let m = mgr.xiangqi.mode;
                        mgr.xiangqi.history = vec![x_rules::create_new_game(m, &mut rng)];
                        mgr.xiangqi.win_rate_history = vec![0.5];
                        mgr.xiangqi.latest_assist = None;
                        mgr.xiangqi.latest_review = None;
                        mgr.xiangqi.review_cursor = None;
                        mgr.xiangqi.notice.clear();
                        if mgr.xiangqi.play_mode == PlayMode::SinglePlayer {
                            spawn_ai_for = Some(GameKind::Xiangqi);
                            if mgr.xiangqi.auto_assist && mgr.xiangqi.human_side == 1 {
                                spawn_assist_for = Some(GameKind::Xiangqi);
                            }
                        }
                    }
                    GameKind::Gomoku => {
                        mgr.gomoku.cancel_all_tasks();
                        if mgr.gomoku.play_mode == PlayMode::OnlineChannel {
                            mgr.gomoku.play_mode = PlayMode::SinglePlayer;
                            mgr.gomoku.active_room_id = None;
                        }
                        let r = mgr.gomoku.rules;
                        mgr.gomoku.history = vec![g_rules::create_new_game(r)];
                        mgr.gomoku.win_rate_history = vec![0.5];
                        mgr.gomoku.latest_assist = None;
                        mgr.gomoku.latest_review = None;
                        mgr.gomoku.review_cursor = None;
                        mgr.gomoku.notice.clear();
                        if mgr.gomoku.play_mode == PlayMode::SinglePlayer {
                            spawn_ai_for = Some(GameKind::Gomoku);
                            if mgr.gomoku.auto_assist && mgr.gomoku.human_side == 1 {
                                spawn_assist_for = Some(GameKind::Gomoku);
                            }
                        }
                    }
                }
            }
            "flip_board" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                match g {
                    GameKind::Xiangqi => mgr.xiangqi.flipped = !mgr.xiangqi.flipped,
                    GameKind::Gomoku => mgr.gomoku.flipped = !mgr.gomoku.flipped,
                }
            }
            "make_move" | "play_best_move" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                let (from_sq, to_sq) = if req.action == "play_best_move" {
                    if !mgr.is_assist_allowed(g) {
                        ok = false;
                        message = "联机对战进行中已禁用一键走子".into();
                        (-1, -1)
                    } else {
                        match g {
                            GameKind::Xiangqi => mgr
                                .xiangqi
                                .latest_assist
                                .as_ref()
                                .and_then(|a| a.candidates.first())
                                .map(|c| (c.from, c.to))
                                .unwrap_or((-1, -1)),
                            GameKind::Gomoku => mgr
                                .gomoku
                                .latest_assist
                                .as_ref()
                                .and_then(|a| a.candidates.first())
                                .map(|c| (c.from, c.to))
                                .unwrap_or((-1, -1)),
                        }
                    }
                } else {
                    (req.from_sq, req.to_sq)
                };

                if ok && to_sq >= 0 {
                    let play_mode = match g {
                        GameKind::Xiangqi => mgr.xiangqi.play_mode,
                        GameKind::Gomoku => mgr.gomoku.play_mode,
                    };
                    if play_mode == PlayMode::OnlineChannel {
                        let rid_opt = match g {
                            GameKind::Xiangqi => mgr.xiangqi.active_room_id.clone(),
                            GameKind::Gomoku => mgr.gomoku.active_room_id.clone(),
                        };
                        if let Some(rid) = rid_opt {
                            let local_id = mgr.local_node_id.clone();
                            let local_name = mgr.local_display_name.clone();
                            if let Some(room) = mgr.hosted_rooms.get_mut(&rid) {
                                match room.apply_player_move(&local_id, from_sq, to_sq) {
                                    Ok(()) => {
                                        let pub_st = room.to_public_state();
                                        wire_broadcast = Some(wire::GameWirePacket {
                                            action: "room_state".into(),
                                            room_id: pub_st.room_id.clone(),
                                            sender_display_name: local_name,
                                            desired_role: String::new(),
                                            from_sq: 0,
                                            to_sq: 0,
                                            accept: false,
                                            public_room: Some(public_room_to_wire(&pub_st)),
                                        });
                                    }
                                    Err(e) => {
                                        ok = false;
                                        message = e;
                                    }
                                }
                            } else if let Some(remote) = mgr.remote_rooms.get(&rid) {
                                if let Some(host_nid) = node_id_from_bytes(&remote.host_node_id) {
                                    wire_unicast = Some((
                                        host_nid,
                                        wire::GameWirePacket {
                                            action: "move".into(),
                                            room_id: rid,
                                            sender_display_name: local_name,
                                            desired_role: String::new(),
                                            from_sq,
                                            to_sq,
                                            accept: false,
                                            public_room: None,
                                        },
                                    ));
                                }
                            }
                        } else {
                            ok = false;
                            message = "请先创建或加入频道联机房间".into();
                        }
                    } else {
                        match g {
                            GameKind::Xiangqi => {
                                let s = &mut mgr.xiangqi;
                                if s.review_cursor.is_some() {
                                    s.review_cursor = None;
                                }
                                let cur = s.current();
                                if cur.is_over {
                                    ok = false;
                                    message = "对局已结束".into();
                                } else if s.play_mode == PlayMode::SinglePlayer
                                    && cur.side_to_move != s.human_side
                                {
                                    ok = false;
                                    message = "AI 思考中".into();
                                } else if !(0..90).contains(&from_sq) || !(0..90).contains(&to_sq) {
                                    ok = false;
                                    message = "坐标越界".into();
                                } else {
                                    let mv = x_rules::encode_move(from_sq as usize, to_sq as usize);
                                    let legal =
                                        x_rules::get_legal_moves(&cur.board, cur.side_to_move, cur.mode);
                                    if !legal.contains(&mv) {
                                        ok = false;
                                        message = "非法着法".into();
                                    } else {
                                        s.cancel_all_tasks();
                                        let next = x_rules::apply_move_to_new_snapshot(
                                            s.current(),
                                            mv,
                                            Some(&s.history),
                                        );
                                        s.history.push(next);
                                        let last_wr = s.win_rate_history.last().copied().unwrap_or(0.5);
                                        s.win_rate_history.push(last_wr);
                                        s.latest_assist = None;
                                        s.latest_review = None;
                                        s.notice.clear();
                                        if s.play_mode == PlayMode::SinglePlayer && !s.current().is_over {
                                            spawn_ai_for = Some(GameKind::Xiangqi);
                                        } else if s.auto_assist && !s.current().is_over {
                                            spawn_assist_for = Some(GameKind::Xiangqi);
                                        }
                                    }
                                }
                            }
                            GameKind::Gomoku => {
                                let s = &mut mgr.gomoku;
                                if s.review_cursor.is_some() {
                                    s.review_cursor = None;
                                }
                                let cur = s.current();
                                if cur.is_over {
                                    ok = false;
                                    message = "对局已结束".into();
                                } else if s.play_mode == PlayMode::SinglePlayer
                                    && cur.side_to_move != s.human_side
                                {
                                    ok = false;
                                    message = "AI 思考中".into();
                                } else {
                                    match g_rules::apply_move_to_new_snapshot(cur, to_sq as usize) {
                                        Ok(next) => {
                                            s.cancel_all_tasks();
                                            s.history.push(next);
                                            let last_wr =
                                                s.win_rate_history.last().copied().unwrap_or(0.5);
                                            s.win_rate_history.push(last_wr);
                                            s.latest_assist = None;
                                            s.latest_review = None;
                                            s.notice.clear();
                                            if s.play_mode == PlayMode::SinglePlayer
                                                && !s.current().is_over
                                            {
                                                spawn_ai_for = Some(GameKind::Gomoku);
                                            } else if s.auto_assist && !s.current().is_over {
                                                spawn_assist_for = Some(GameKind::Gomoku);
                                            }
                                        }
                                        Err(e) => {
                                            ok = false;
                                            message = e.clone();
                                            s.notice = e;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            "undo" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                let play_mode = match g {
                    GameKind::Xiangqi => mgr.xiangqi.play_mode,
                    GameKind::Gomoku => mgr.gomoku.play_mode,
                };
                if play_mode == PlayMode::OnlineChannel {
                    let rid_opt = match g {
                        GameKind::Xiangqi => mgr.xiangqi.active_room_id.clone(),
                        GameKind::Gomoku => mgr.gomoku.active_room_id.clone(),
                    };
                    if let Some(rid) = rid_opt {
                        let local_id = mgr.local_node_id.clone();
                        let local_name = mgr.local_display_name.clone();
                        if let Some(room) = mgr.hosted_rooms.get_mut(&rid) {
                            match room.request_undo(&local_id) {
                                Ok(()) => {
                                    let pub_st = room.to_public_state();
                                    wire_broadcast = Some(wire::GameWirePacket {
                                        action: "room_state".into(),
                                        room_id: pub_st.room_id.clone(),
                                        sender_display_name: local_name,
                                        desired_role: String::new(),
                                        from_sq: 0,
                                        to_sq: 0,
                                        accept: false,
                                        public_room: Some(public_room_to_wire(&pub_st)),
                                    });
                                }
                                Err(e) => {
                                    ok = false;
                                    message = e;
                                }
                            }
                        } else if let Some(remote) = mgr.remote_rooms.get(&rid)
                            && let Some(host_nid) = node_id_from_bytes(&remote.host_node_id)
                        {
                            wire_unicast = Some((
                                host_nid,
                                wire::GameWirePacket {
                                    action: "request_undo".into(),
                                    room_id: rid,
                                    sender_display_name: local_name,
                                    desired_role: String::new(),
                                    from_sq: 0,
                                    to_sq: 0,
                                    accept: false,
                                    public_room: None,
                                },
                            ));
                        }
                    }
                } else {
                    match g {
                        GameKind::Xiangqi => {
                            let s = &mut mgr.xiangqi;
                            s.cancel_all_tasks();
                            s.review_cursor = None;
                            let steps = if s.play_mode == PlayMode::SinglePlayer
                                && s.current().side_to_move == s.human_side
                                && s.history.len() >= 3
                            {
                                2
                            } else {
                                1
                            };
                            for _ in 0..steps {
                                if s.history.len() > 1 {
                                    s.history.pop();
                                    if s.win_rate_history.len() > 1 {
                                        s.win_rate_history.pop();
                                    }
                                }
                            }
                            s.latest_assist = None;
                            s.latest_review = None;
                            if s.play_mode == PlayMode::SinglePlayer
                                && s.current().side_to_move != s.human_side
                            {
                                spawn_ai_for = Some(GameKind::Xiangqi);
                            } else if s.auto_assist {
                                spawn_assist_for = Some(GameKind::Xiangqi);
                            }
                        }
                        GameKind::Gomoku => {
                            let s = &mut mgr.gomoku;
                            s.cancel_all_tasks();
                            s.review_cursor = None;
                            let steps = if s.play_mode == PlayMode::SinglePlayer
                                && s.current().side_to_move == s.human_side
                                && s.history.len() >= 3
                            {
                                2
                            } else {
                                1
                            };
                            for _ in 0..steps {
                                if s.history.len() > 1 {
                                    s.history.pop();
                                    if s.win_rate_history.len() > 1 {
                                        s.win_rate_history.pop();
                                    }
                                }
                            }
                            s.latest_assist = None;
                            s.latest_review = None;
                            if s.play_mode == PlayMode::SinglePlayer
                                && s.current().side_to_move != s.human_side
                            {
                                spawn_ai_for = Some(GameKind::Gomoku);
                            } else if s.auto_assist {
                                spawn_assist_for = Some(GameKind::Gomoku);
                            }
                        }
                    }
                }
            }
            "respond_undo" | "offer_draw" | "respond_draw" | "resign" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                let play_mode = match g {
                    GameKind::Xiangqi => mgr.xiangqi.play_mode,
                    GameKind::Gomoku => mgr.gomoku.play_mode,
                };
                if play_mode == PlayMode::OnlineChannel {
                    let rid_opt = match g {
                        GameKind::Xiangqi => mgr.xiangqi.active_room_id.clone(),
                        GameKind::Gomoku => mgr.gomoku.active_room_id.clone(),
                    };
                    if let Some(rid) = rid_opt {
                        let local_id = mgr.local_node_id.clone();
                        let local_name = mgr.local_display_name.clone();
                        let wire_act = if req.action == "offer_draw" {
                            "request_draw"
                        } else {
                            req.action.as_str()
                        };
                        if let Some(room) = mgr.hosted_rooms.get_mut(&rid) {
                            let res = match wire_act {
                                "respond_undo" => room.respond_undo(&local_id, req.bool_arg),
                                "request_draw" => room.request_draw(&local_id),
                                "respond_draw" => room.respond_draw(&local_id, req.bool_arg),
                                "resign" => room.resign(&local_id),
                                _ => Ok(()),
                            };
                            match res {
                                Ok(()) => {
                                    let pub_st = room.to_public_state();
                                    wire_broadcast = Some(wire::GameWirePacket {
                                        action: "room_state".into(),
                                        room_id: pub_st.room_id.clone(),
                                        sender_display_name: local_name,
                                        desired_role: String::new(),
                                        from_sq: 0,
                                        to_sq: 0,
                                        accept: false,
                                        public_room: Some(public_room_to_wire(&pub_st)),
                                    });
                                }
                                Err(e) => {
                                    ok = false;
                                    message = e;
                                }
                            }
                        } else if let Some(remote) = mgr.remote_rooms.get(&rid)
                            && let Some(host_nid) = node_id_from_bytes(&remote.host_node_id)
                        {
                            wire_unicast = Some((
                                host_nid,
                                wire::GameWirePacket {
                                    action: wire_act.into(),
                                    room_id: rid,
                                    sender_display_name: local_name,
                                    desired_role: String::new(),
                                    from_sq: 0,
                                    to_sq: 0,
                                    accept: req.bool_arg,
                                    public_room: None,
                                },
                            ));
                        }
                    }
                } else if req.action == "resign" || req.action == "offer_draw" {
                    let is_draw = req.action == "offer_draw";
                    match g {
                        GameKind::Xiangqi => {
                            let s = &mut mgr.xiangqi;
                            s.cancel_all_tasks();
                            let side = if s.play_mode == PlayMode::SinglePlayer {
                                s.human_side
                            } else {
                                s.current().side_to_move
                            };
                            if let Some(cur) = s.history.last_mut()
                                && !cur.is_over
                            {
                                cur.is_over = true;
                                if is_draw {
                                    cur.winner = 0;
                                    cur.reason = "协议和棋".into();
                                } else {
                                    cur.winner = -side;
                                    cur.reason = if side == 1 { "红方认输" } else { "黑方认输" }.into();
                                }
                            }
                        }
                        GameKind::Gomoku => {
                            let s = &mut mgr.gomoku;
                            s.cancel_all_tasks();
                            let side = if s.play_mode == PlayMode::SinglePlayer {
                                s.human_side
                            } else {
                                s.current().side_to_move
                            };
                            if let Some(cur) = s.history.last_mut()
                                && !cur.is_over
                            {
                                cur.is_over = true;
                                if is_draw {
                                    cur.winner = 0;
                                    cur.reason = "协议和棋".into();
                                } else {
                                    cur.winner = -side;
                                    cur.reason = if side == 1 { "黑方认输" } else { "白方认输" }.into();
                                }
                            }
                        }
                    }
                }
            }
            "request_hint" => {
                let g = {
                    let mgr = self.games.lock().expect("games lock");
                    GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game)
                };
                spawn_assist_for = Some(g);
            }
            "start_review" => {
                let g = {
                    let mgr = self.games.lock().expect("games lock");
                    GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game)
                };
                spawn_review_for = Some(g);
            }
            "cancel_review" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                match g {
                    GameKind::Xiangqi => {
                        mgr.xiangqi.review_cancel.cancel();
                        mgr.xiangqi.review_running = false;
                    }
                    GameKind::Gomoku => {
                        mgr.gomoku.review_cancel.cancel();
                        mgr.gomoku.review_running = false;
                    }
                }
            }
            "set_review_cursor" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                match g {
                    GameKind::Xiangqi => {
                        if req.int_arg < 0 {
                            mgr.xiangqi.review_cursor = None;
                        } else {
                            let max_idx = mgr.xiangqi.history.len().saturating_sub(1);
                            mgr.xiangqi.review_cursor = Some((req.int_arg as usize).min(max_idx));
                        }
                    }
                    GameKind::Gomoku => {
                        if req.int_arg < 0 {
                            mgr.gomoku.review_cursor = None;
                        } else {
                            let max_idx = mgr.gomoku.history.len().saturating_sub(1);
                            mgr.gomoku.review_cursor = Some((req.int_arg as usize).min(max_idx));
                        }
                    }
                }
            }
            "create_online_room" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                mgr.active_game = g;
                let variant = match g {
                    GameKind::Xiangqi => mgr.xiangqi.mode as i32,
                    GameKind::Gomoku => mgr.gomoku.rules as i32,
                };
                let host_side = if req.int_arg < 0 { -1 } else { 1 };
                let pub_st = mgr.create_hosted_room(
                    ch.clone(),
                    g,
                    variant,
                    host_side,
                    req.target_node_id.clone(),
                );
                let local_name = mgr.local_display_name.clone();
                wire_broadcast = Some(wire::GameWirePacket {
                    action: "room_state".into(),
                    room_id: pub_st.room_id.clone(),
                    sender_display_name: local_name,
                    desired_role: String::new(),
                    from_sq: 0,
                    to_sq: 0,
                    accept: false,
                    public_room: Some(public_room_to_wire(&pub_st)),
                });
                message = format!("已创建联机房间 {}", pub_st.room_id);
            }
            "join_online_room" => {
                let rid = req.text_arg.trim().to_string();
                let desired_role = if req.int_arg == 0 { "spectator" } else { "auto" };
                let mut mgr = self.games.lock().expect("games lock");
                let local_id = mgr.local_node_id.clone();
                let local_name = mgr.local_display_name.clone();
                if let Some(room) = mgr.hosted_rooms.get_mut(&rid) {
                    let gk = room.game_kind;
                    let role = room.join_peer(local_id, local_name.clone(), desired_role);
                    let pub_st = room.to_public_state();
                    mgr.active_game = gk;
                    match gk {
                        GameKind::Xiangqi => {
                            mgr.xiangqi.cancel_all_tasks();
                            mgr.xiangqi.play_mode = PlayMode::OnlineChannel;
                            mgr.xiangqi.active_room_id = Some(rid.clone());
                            mgr.xiangqi.flipped = role == SeatRole::Second;
                            mgr.xiangqi.auto_assist = false;
                        }
                        GameKind::Gomoku => {
                            mgr.gomoku.cancel_all_tasks();
                            mgr.gomoku.play_mode = PlayMode::OnlineChannel;
                            mgr.gomoku.active_room_id = Some(rid.clone());
                            mgr.gomoku.auto_assist = false;
                        }
                    }
                    wire_broadcast = Some(wire::GameWirePacket {
                        action: "room_state".into(),
                        room_id: rid,
                        sender_display_name: local_name,
                        desired_role: String::new(),
                        from_sq: 0,
                        to_sq: 0,
                        accept: false,
                        public_room: Some(public_room_to_wire(&pub_st)),
                    });
                } else if let Some(remote) = mgr.remote_rooms.get(&rid).cloned() {
                    let gk = remote.game_kind;
                    mgr.active_game = gk;
                    match gk {
                        GameKind::Xiangqi => {
                            mgr.xiangqi.cancel_all_tasks();
                            mgr.xiangqi.play_mode = PlayMode::OnlineChannel;
                            mgr.xiangqi.active_room_id = Some(rid.clone());
                            mgr.xiangqi.auto_assist = false;
                        }
                        GameKind::Gomoku => {
                            mgr.gomoku.cancel_all_tasks();
                            mgr.gomoku.play_mode = PlayMode::OnlineChannel;
                            mgr.gomoku.active_room_id = Some(rid.clone());
                            mgr.gomoku.auto_assist = false;
                        }
                    }
                    if let Some(host_nid) = node_id_from_bytes(&remote.host_node_id) {
                        wire_unicast = Some((
                            host_nid,
                            wire::GameWirePacket {
                                action: "join".into(),
                                room_id: rid,
                                sender_display_name: local_name,
                                desired_role: desired_role.into(),
                                from_sq: 0,
                                to_sq: 0,
                                accept: false,
                                public_room: None,
                            },
                        ));
                    }
                } else {
                    ok = false;
                    message = "未找到该联机房间".into();
                }
            }
            "leave_online_room" | "close_online_room" => {
                let mut mgr = self.games.lock().expect("games lock");
                let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                let rid_opt = if !req.text_arg.trim().is_empty() {
                    Some(req.text_arg.trim().to_string())
                } else {
                    match g {
                        GameKind::Xiangqi => mgr.xiangqi.active_room_id.clone(),
                        GameKind::Gomoku => mgr.gomoku.active_room_id.clone(),
                    }
                };
                if let Some(rid) = rid_opt {
                    let local_name = mgr.local_display_name.clone();
                    if mgr.hosted_rooms.remove(&rid).is_some() {
                        wire_broadcast = Some(wire::GameWirePacket {
                            action: "room_closed".into(),
                            room_id: rid.clone(),
                            sender_display_name: local_name,
                            desired_role: String::new(),
                            from_sq: 0,
                            to_sq: 0,
                            accept: false,
                            public_room: None,
                        });
                    } else if let Some(remote) = mgr.remote_rooms.get(&rid)
                        && let Some(host_nid) = node_id_from_bytes(&remote.host_node_id)
                    {
                        wire_unicast = Some((
                            host_nid,
                            wire::GameWirePacket {
                                action: "leave".into(),
                                room_id: rid.clone(),
                                sender_display_name: local_name,
                                desired_role: String::new(),
                                from_sq: 0,
                                to_sq: 0,
                                accept: false,
                                public_room: None,
                            },
                        ));
                    }
                    if mgr.xiangqi.active_room_id.as_deref() == Some(&rid) {
                        mgr.xiangqi.active_room_id = None;
                    }
                    if mgr.gomoku.active_room_id.as_deref() == Some(&rid) {
                        mgr.gomoku.active_room_id = None;
                    }
                }
            }
            "send_summary_to_chat" => {
                let summary = {
                    let mgr = self.games.lock().expect("games lock");
                    mgr.format_chat_summary(&ch)
                };
                chat_post_body = Some(summary);
                message = "已发送到当前频道聊天".into();
            }
            "save_game" => {
                let (summary, payload_json) = {
                    let mgr = self.games.lock().expect("games lock");
                    let g = GameKind::from_id(&req.game_id).unwrap_or(mgr.active_game);
                    let ts = now_ms();
                    let save_id = format!("{}-{ts}", g.as_id());
                    let custom_title = req.text_arg.trim().to_string();
                    match g {
                        GameKind::Xiangqi => {
                            let s = &mgr.xiangqi;
                            let cur = s.current();
                            let title = if custom_title.is_empty() {
                                format!(
                                    "象棋 Lv.{} · {}步",
                                    s.ai_level,
                                    s.history.len().saturating_sub(1)
                                )
                            } else {
                                custom_title
                            };
                            let payload = XiangqiSavePayload {
                                version: 2,
                                mode: s.mode,
                                human_side: s.human_side,
                                ai_level: s.ai_level,
                                win_rate_history: s.win_rate_history.clone(),
                                history: s.history.clone(),
                            };
                            let json = serde_json::to_string(&payload).unwrap_or_default();
                            let sum = StoredGameSaveSummary {
                                id: save_id,
                                game_id: "xiangqi".into(),
                                title,
                                variant: s.mode as i32,
                                ai_level: s.ai_level,
                                move_count: s.history.len().saturating_sub(1) as i32,
                                is_over: cur.is_over,
                                winner: cur.winner,
                                reason: cur.reason.clone(),
                                saved_at_ms: ts,
                            };
                            (sum, json)
                        }
                        GameKind::Gomoku => {
                            let s = &mgr.gomoku;
                            let cur = s.current();
                            let title = if custom_title.is_empty() {
                                format!(
                                    "五子棋 Lv.{} · {}手",
                                    s.ai_level,
                                    s.history.len().saturating_sub(1)
                                )
                            } else {
                                custom_title
                            };
                            let payload = GomokuSavePayload {
                                version: 1,
                                rules: s.rules,
                                human_side: s.human_side,
                                ai_level: s.ai_level,
                                win_rate_history: s.win_rate_history.clone(),
                                history: s.history.clone(),
                            };
                            let json = serde_json::to_string(&payload).unwrap_or_default();
                            let sum = StoredGameSaveSummary {
                                id: save_id,
                                game_id: "gomoku".into(),
                                title,
                                variant: s.rules as i32,
                                ai_level: s.ai_level,
                                move_count: s.history.len().saturating_sub(1) as i32,
                                is_over: cur.is_over,
                                winner: cur.winner,
                                reason: cur.reason.clone(),
                                saved_at_ms: ts,
                            };
                            (sum, json)
                        }
                    }
                };
                self.store.upsert_game_save(&summary, &payload_json)?;
                message = format!("已保存棋局：{}", summary.title);
            }
            "load_save" => {
                let save_id = req.text_arg.trim();
                if let Some((game_id, payload_json)) = self.store.load_game_save(save_id)? {
                    let mut mgr = self.games.lock().expect("games lock");
                    match game_id.as_str() {
                        "xiangqi" => {
                            if let Ok(p) = serde_json::from_str::<XiangqiSavePayload>(&payload_json)
                                && !p.history.is_empty()
                            {
                                mgr.active_game = GameKind::Xiangqi;
                                let s = &mut mgr.xiangqi;
                                s.cancel_all_tasks();
                                s.play_mode = PlayMode::SinglePlayer;
                                s.active_room_id = None;
                                s.mode = p.mode;
                                s.human_side = p.human_side;
                                s.ai_level = p.ai_level.clamp(1, 10);
                                s.flipped = p.human_side < 0;
                                s.history = p.history;
                                s.win_rate_history = if p.win_rate_history.is_empty() {
                                    vec![0.5]
                                } else {
                                    p.win_rate_history
                                };
                                s.review_cursor = None;
                                s.latest_assist = None;
                                s.latest_review = None;
                                s.notice = "已读取棋局存档".into();
                                if !s.current().is_over && s.current().side_to_move != s.human_side {
                                    spawn_ai_for = Some(GameKind::Xiangqi);
                                }
                            } else {
                                ok = false;
                                message = "象棋存档损坏".into();
                            }
                        }
                        "gomoku" => {
                            if let Ok(p) = serde_json::from_str::<GomokuSavePayload>(&payload_json)
                                && !p.history.is_empty()
                            {
                                mgr.active_game = GameKind::Gomoku;
                                let s = &mut mgr.gomoku;
                                s.cancel_all_tasks();
                                s.play_mode = PlayMode::SinglePlayer;
                                s.active_room_id = None;
                                s.rules = p.rules;
                                s.human_side = p.human_side;
                                s.ai_level = p.ai_level.clamp(1, 10);
                                s.history = p.history;
                                s.win_rate_history = if p.win_rate_history.is_empty() {
                                    vec![0.5]
                                } else {
                                    p.win_rate_history
                                };
                                s.review_cursor = None;
                                s.latest_assist = None;
                                s.latest_review = None;
                                s.notice = "已读取棋局存档".into();
                                if !s.current().is_over && s.current().side_to_move != s.human_side {
                                    spawn_ai_for = Some(GameKind::Gomoku);
                                }
                            } else {
                                ok = false;
                                message = "五子棋存档损坏".into();
                            }
                        }
                        _ => {
                            ok = false;
                            message = "未知游戏类型存档".into();
                        }
                    }
                } else {
                    ok = false;
                    message = "未找到该存档".into();
                }
            }
            "delete_save" => {
                let save_id = req.text_arg.trim();
                self.store.delete_game_save(save_id)?;
                message = "已删除存档".into();
            }
            other => {
                ok = false;
                message = format!("Unknown game action: {other}");
            }
        }

        if let Some(pkt) = wire_broadcast {
            self.mesh.broadcast_game_wire(pkt).await;
        }
        if let Some((target_nid, pkt)) = wire_unicast {
            let _ = self.mesh.send_game_wire(target_nid, pkt).await;
        }
        if let Some(body) = chat_post_body {
            let _ = self
                .send_message(ipc::SendMessageRequest {
                    channel_id: ch.clone(),
                    body_text: body,
                    attachment_file_id: Vec::new(),
                    reply_to_event_id: Vec::new(),
                    local_image_path: String::new(),
                    attachment_file_ids: Vec::new(),
                    local_attachment_paths: Vec::new(),
                })
                .await;
        }

        if let Some(g) = spawn_ai_for {
            self.spawn_ai_turn_if_needed(g, ch.clone());
        }
        if let Some(g) = spawn_assist_for {
            self.spawn_assist(g, ch.clone());
        }
        if let Some(g) = spawn_review_for {
            self.spawn_review(g, ch.clone());
        }

        let state = self.build_game_snapshot_proto(&ch);
        let saves = state.saves.clone();
        if req.action != "get_state" && req.action != "list_saves" {
            self.emit_event(event::Payload::GameStateChanged(ipc::GameStateChanged {
                state: Some(state.clone()),
            }));
        }

        Ok(ipc::GameActionResponse {
            ok,
            message,
            state: Some(state),
            saves,
        })
    }
}
