//! Pure-Rust Cairo vector Games workspace for `wireloom-ui-gtk4` (Yijie Xiangqi + Gomoku 15x15).
//! Thin UI shell over `ipc::GameStateSnapshot` & `ipc::GameActionRequest` — zero rules/AI logic here.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::cairo;
use gtk4::prelude::*;
use wireloom_proto::ipc::v1 as ipc;
use wireloom_ui_common::games_ui::{
    GM_BOARD_BG_RGB, GM_FORBIDDEN_RGB, GM_GRID_LINE_RGB, GM_STAR_DOT_RGB, GM_STAR_POINTS,
    GM_WIN_LINE_RGB, XQ_BLACK_INK_RGB, XQ_BOARD_BG_RGB, XQ_BOARD_FRAME_RGB, XQ_GRID_LINE_RGB,
    XQ_HINT_ARROW_RGB, XQ_LAST_MOVE_RGB, XQ_PIECE_FILL_RGB, XQ_PIECE_HIDDEN_BLACK_RGB,
    XQ_PIECE_HIDDEN_RED_RGB, XQ_RED_INK_RGB, XQ_RIVER_TEXT_RGB, XQ_SELECT_RING_RGB,
    gm_cell_to_vis, gm_vis_to_cell, move_grade_badge, xq_piece_char, xq_slot_corner_char,
    xq_sq_to_vis, xq_vis_to_sq,
};
use wireloom_ui_common::{Strings, ThemeTokens};

fn set_rgb(cr: &cairo::Context, hex: u32) {
    cr.set_source_rgb(
        ((hex >> 16) & 0xff) as f64 / 255.0,
        ((hex >> 8) & 0xff) as f64 / 255.0,
        (hex & 0xff) as f64 / 255.0,
    );
}

fn set_rgba(cr: &cairo::Context, hex: u32, a: f64) {
    cr.set_source_rgba(
        ((hex >> 16) & 0xff) as f64 / 255.0,
        ((hex >> 8) & 0xff) as f64 / 255.0,
        (hex & 0xff) as f64 / 255.0,
        a,
    );
}

#[derive(Clone)]
pub struct GamesGtkWidget {
    pub root_paned: gtk4::Paned,
    pub chat_slot: gtk4::Box,
    state: Rc<RefCell<ipc::GameStateSnapshot>>,
    selected_sq: Rc<Cell<i32>>,
    accent_rgb: Rc<Cell<u32>>,
    board_area: gtk4::DrawingArea,
    spark_area: gtk4::DrawingArea,
    turn_lbl: gtk4::Label,
    top_info_lbl: gtk4::Label,
    bot_info_lbl: gtk4::Label,
    notice_lbl: gtk4::Label,
    level_lbl: gtk4::Label,
    side_btn: gtk4::Button,
    auto_assist_btn: gtk4::Button,
    hint_btn: gtk4::Button,
    xq_btn: gtk4::Button,
    gm_btn: gtk4::Button,
    mode_ai_btn: gtk4::Button,
    mode_local_btn: gtk4::Button,
    mode_online_btn: gtk4::Button,
    var0_btn: gtk4::Button,
    var1_btn: gtk4::Button,
    var2_btn: gtk4::Button,
    online_bar: gtk4::Box,
    rooms_box: gtk4::Box,
    pending_box: gtk4::Box,
    assist_box: gtk4::Box,
    moves_box: gtk4::Box,
    review_box: gtk4::Box,
    saves_box: gtk4::Box,
    side_panel: gtk4::Box,
    target_btn: gtk4::Button,
    leave_room_btn: gtk4::Button,
    review_start_btn: gtk4::Button,
    review_prog_lbl: gtk4::Label,
    send_action: Rc<dyn Fn(ipc::GameActionRequest)>,
}

impl GamesGtkWidget {
    pub fn new(
        s0: &'static Strings,
        init_accent: u32,
        send_action: Rc<dyn Fn(ipc::GameActionRequest)>,
        cycle_target: Rc<dyn Fn() -> (Vec<u8>, String)>,
        current_target: Rc<dyn Fn() -> (Vec<u8>, String)>,
    ) -> Self {
        let state = Rc::new(RefCell::new(ipc::GameStateSnapshot {
            active_game: "xiangqi".into(),
            ai_level: 5,
            assist_level: 6,
            human_side: 1,
            side_to_move: 1,
            first_win_rate: 0.5,
            assist_allowed: true,
            review_cursor: -1,
            ..Default::default()
        }));
        let selected_sq = Rc::new(Cell::new(-1i32));
        let accent_rgb = Rc::new(Cell::new(init_accent));

        let root_paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
        root_paned.set_hexpand(true);
        root_paned.set_vexpand(true);
        root_paned.set_shrink_start_child(false);
        root_paned.set_shrink_end_child(false);

        let left_stage = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        left_stage.set_hexpand(true);
        left_stage.set_vexpand(true);
        left_stage.set_margin_top(6);
        left_stage.set_margin_bottom(6);
        left_stage.set_margin_start(8);
        left_stage.set_margin_end(6);

        // 1. Compact Top Control Bar
        let top_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        let xq_btn = gtk4::Button::with_label(s0.game_xiangqi);
        let gm_btn = gtk4::Button::with_label(s0.game_gomoku);
        let mode_ai_btn = gtk4::Button::with_label(s0.game_mode_ai);
        let mode_local_btn = gtk4::Button::with_label(s0.game_mode_local);
        let mode_online_btn = gtk4::Button::with_label(s0.game_mode_online);
        let var0_btn = gtk4::Button::with_label(s0.xq_variant_normal);
        let var1_btn = gtk4::Button::with_label(s0.xq_variant_semiblind);
        let var2_btn = gtk4::Button::with_label(s0.xq_variant_fullblind);
        let side_btn = gtk4::Button::with_label(s0.game_side_red);
        let lv_minus = gtk4::Button::with_label("-");
        let level_lbl = gtk4::Label::new(Some("Lv.5"));
        let lv_plus = gtk4::Button::with_label("+");
        let auto_assist_btn = gtk4::Button::with_label(s0.game_auto_assist);
        let turn_lbl = gtk4::Label::new(Some("红方走棋"));
        turn_lbl.set_hexpand(true);
        turn_lbl.set_halign(gtk4::Align::End);
        let panel_toggle_btn = gtk4::Button::with_label(s0.game_toggle_panel);
        let chat_toggle_btn = gtk4::Button::with_label(s0.game_toggle_chat);

        for w in [
            xq_btn.upcast_ref::<gtk4::Widget>(),
            gm_btn.upcast_ref(),
            mode_ai_btn.upcast_ref(),
            mode_local_btn.upcast_ref(),
            mode_online_btn.upcast_ref(),
            var0_btn.upcast_ref(),
            var1_btn.upcast_ref(),
            var2_btn.upcast_ref(),
            side_btn.upcast_ref(),
            lv_minus.upcast_ref(),
            level_lbl.upcast_ref(),
            lv_plus.upcast_ref(),
            auto_assist_btn.upcast_ref(),
            turn_lbl.upcast_ref(),
            panel_toggle_btn.upcast_ref(),
            chat_toggle_btn.upcast_ref(),
        ] {
            top_bar.append(w);
        }
        left_stage.append(&top_bar);

        // 2. Online Room / Invite Bar
        let online_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        let target_btn = gtk4::Button::with_label(&format!("🎯 {}", s0.game_online_all_channel));
        let invite_btn = gtk4::Button::with_label(s0.game_online_invite);
        invite_btn.add_css_class("suggested-action");
        let post_chat_btn = gtk4::Button::with_label(s0.game_send_to_chat);
        let leave_room_btn = gtk4::Button::with_label(s0.game_online_leave);
        leave_room_btn.set_visible(false);
        let rooms_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        rooms_box.set_hexpand(true);
        online_bar.append(&target_btn);
        online_bar.append(&invite_btn);
        online_bar.append(&post_chat_btn);
        online_bar.append(&leave_room_btn);
        online_bar.append(&rooms_box);
        online_bar.set_visible(false);
        left_stage.append(&online_bar);

        // Pending undo/draw bar
        let pending_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        pending_box.set_visible(false);
        left_stage.append(&pending_box);

        // 3. Middle Play Row: [Board Column] + [Collapsible 4-Tab Side Panel]
        let play_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        play_row.set_hexpand(true);
        play_row.set_vexpand(true);

        let board_col = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        board_col.set_hexpand(true);
        board_col.set_vexpand(true);

        let top_info_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let top_info_lbl = gtk4::Label::new(Some("—"));
        top_info_lbl.set_halign(gtk4::Align::Start);
        let notice_lbl = gtk4::Label::new(None);
        notice_lbl.set_hexpand(true);
        notice_lbl.set_halign(gtk4::Align::End);
        top_info_row.append(&top_info_lbl);
        top_info_row.append(&notice_lbl);
        board_col.append(&top_info_row);

        let board_area = gtk4::DrawingArea::new();
        board_area.set_hexpand(true);
        board_area.set_vexpand(true);
        board_area.set_content_width(420);
        board_area.set_content_height(460);
        board_col.append(&board_area);

        let bot_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        let bot_info_lbl = gtk4::Label::new(Some("—"));
        bot_info_lbl.set_hexpand(true);
        bot_info_lbl.set_halign(gtk4::Align::Start);
        let new_btn = gtk4::Button::with_label(s0.game_new);
        let flip_btn = gtk4::Button::with_label(s0.game_flip);
        let undo_btn = gtk4::Button::with_label(s0.game_undo);
        let hint_btn = gtk4::Button::with_label(s0.game_hint);
        hint_btn.add_css_class("suggested-action");
        let save_btn = gtk4::Button::with_label(s0.game_save);
        let draw_btn = gtk4::Button::with_label(s0.game_draw);
        let resign_btn = gtk4::Button::with_label(s0.game_resign);
        resign_btn.add_css_class("destructive-action");
        for w in [
            bot_info_lbl.upcast_ref::<gtk4::Widget>(),
            new_btn.upcast_ref(),
            flip_btn.upcast_ref(),
            undo_btn.upcast_ref(),
            hint_btn.upcast_ref(),
            save_btn.upcast_ref(),
            draw_btn.upcast_ref(),
            resign_btn.upcast_ref(),
        ] {
            bot_bar.append(w);
        }
        board_col.append(&bot_bar);
        play_row.append(&board_col);

        // 4-Tab Collapsible Side Panel
        let side_panel = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        side_panel.set_width_request(280);
        side_panel.set_hexpand(false);
        side_panel.set_vexpand(true);

        let tab_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 3);
        let tab_assist_btn = gtk4::Button::with_label(s0.game_tab_assist);
        let tab_moves_btn = gtk4::Button::with_label(s0.game_tab_moves);
        let tab_review_btn = gtk4::Button::with_label(s0.game_tab_review);
        let tab_saves_btn = gtk4::Button::with_label(s0.game_tab_saves);
        for b in [&tab_assist_btn, &tab_moves_btn, &tab_review_btn, &tab_saves_btn] {
            tab_bar.append(b);
        }
        side_panel.append(&tab_bar);

        let panel_stack = gtk4::Stack::new();
        panel_stack.set_vexpand(true);
        panel_stack.set_hexpand(true);

        let assist_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let assist_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&assist_box)
            .build();
        panel_stack.add_named(&assist_scroll, Some("assist"));

        let moves_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let moves_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&moves_box)
            .build();
        panel_stack.add_named(&moves_scroll, Some("moves"));

        let review_outer = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let review_start_btn = gtk4::Button::with_label(s0.game_start_review);
        review_start_btn.add_css_class("suggested-action");
        let review_prog_lbl = gtk4::Label::new(None);
        review_prog_lbl.set_halign(gtk4::Align::Start);
        let spark_area = gtk4::DrawingArea::new();
        spark_area.set_content_height(64);
        spark_area.set_hexpand(true);
        let review_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let review_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&review_box)
            .build();
        review_outer.append(&review_start_btn);
        review_outer.append(&review_prog_lbl);
        review_outer.append(&spark_area);
        review_outer.append(&review_scroll);
        panel_stack.add_named(&review_outer, Some("review"));

        let saves_box = gtk4::Box::new(gtk4::Orientation::Vertical, 5);
        let saves_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&saves_box)
            .build();
        panel_stack.add_named(&saves_scroll, Some("saves"));

        side_panel.append(&panel_stack);
        play_row.append(&side_panel);
        left_stage.append(&play_row);

        // Right collapsible FH6 Chat Slot
        let chat_slot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        chat_slot.set_hexpand(true);
        chat_slot.set_vexpand(true);
        chat_slot.set_width_request(320);

        root_paned.set_start_child(Some(&left_stage));
        root_paned.set_end_child(Some(&chat_slot));

        // Tab switching
        for (btn, name) in [
            (&tab_assist_btn, "assist"),
            (&tab_moves_btn, "moves"),
            (&tab_review_btn, "review"),
            (&tab_saves_btn, "saves"),
        ] {
            let ps = panel_stack.clone();
            btn.connect_clicked(move |_| ps.set_visible_child_name(name));
        }

        // Panel & Chat toggles
        {
            let sp = side_panel.clone();
            panel_toggle_btn.connect_clicked(move |_| sp.set_visible(!sp.is_visible()));
        }
        {
            let cs = chat_slot.clone();
            chat_toggle_btn.connect_clicked(move |_| cs.set_visible(!cs.is_visible()));
        }

        // Cairo Board Draw
        {
            let st_c = state.clone();
            let sel_c = selected_sq.clone();
            let acc_c = accent_rgb.clone();
            board_area.set_draw_func(move |_, cr, w, h| {
                let st = st_c.borrow();
                let wf = w as f64;
                let hf = h as f64;
                if st.active_game == "gomoku" {
                    draw_gomoku_cairo(cr, wf, hf, &st, acc_c.get());
                } else {
                    draw_xiangqi_cairo(cr, wf, hf, &st, sel_c.get(), acc_c.get());
                }
            });
        }

        // Cairo WinRate Sparkline Draw
        {
            let st_c = state.clone();
            let acc_c = accent_rgb.clone();
            spark_area.set_draw_func(move |_, cr, w, h| {
                let st = st_c.borrow();
                let wf = w as f64;
                let hf = h as f64;
                set_rgb(cr, 0x121212);
                cr.rectangle(0.0, 0.0, wf, hf);
                let _ = cr.fill();
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
                cr.set_line_width(1.0);
                cr.move_to(0.0, hf * 0.5);
                cr.line_to(wf, hf * 0.5);
                let _ = cr.stroke();
                let curve = st
                    .review_summary
                    .as_ref()
                    .map(|r| r.first_win_rate_curve.as_slice())
                    .unwrap_or(st.win_rate_history.as_slice());
                if curve.len() >= 2 {
                    set_rgb(cr, acc_c.get());
                    cr.set_line_width(2.0);
                    let n = (curve.len() - 1) as f64;
                    for (i, &wr) in curve.iter().enumerate() {
                        let x = (i as f64 / n) * wf;
                        let y = (1.0 - wr.clamp(0.0, 1.0)) * (hf - 6.0) + 3.0;
                        if i == 0 {
                            cr.move_to(x, y);
                        } else {
                            cr.line_to(x, y);
                        }
                    }
                    let _ = cr.stroke();
                }
            });
        }

        // Board Click Gesture
        {
            let gesture = gtk4::GestureClick::new();
            let st_c = state.clone();
            let sel_c = selected_sq.clone();
            let ba = board_area.clone();
            let send = send_action.clone();
            gesture.connect_pressed(move |_, _, x, y| {
                let st = st_c.borrow();
                if st.is_over || st.thinking {
                    return;
                }
                let wf = ba.width() as f64;
                let hf = ba.height() as f64;
                if st.active_game == "gomoku" {
                    let side = wf.min(hf).max(80.0);
                    let ox = (wf - side) * 0.5;
                    let oy = (hf - side) * 0.5;
                    let pad = side * 0.055;
                    let cell = (side - pad * 2.0) / 14.0;
                    let col = ((x - (ox + pad)) / cell).round() as i32;
                    let row = ((y - (oy + pad)) / cell).round() as i32;
                    if (0..15).contains(&col) && (0..15).contains(&row) {
                        let idx = gm_vis_to_cell(col as usize, row as usize, st.flipped) as i32;
                        if st.gomoku_board.get(idx as usize).copied().unwrap_or(1) == 0 {
                            send(ipc::GameActionRequest {
                                action: "make_move".into(),
                                from_sq: idx,
                                to_sq: idx,
                                ..Default::default()
                            });
                        }
                    }
                } else {
                    let cell = (wf / 9.4).min(hf / 10.4).max(16.0);
                    let bw = cell * 8.0;
                    let bh = cell * 9.0;
                    let ox = (wf - bw) * 0.5;
                    let oy = (hf - bh) * 0.5;
                    let col = ((x - ox) / cell).round() as i32;
                    let row = ((y - oy) / cell).round() as i32;
                    if (0..9).contains(&col) && (0..10).contains(&row) {
                        let sq = xq_vis_to_sq(col as usize, row as usize, st.flipped) as i32;
                        let pc = st.xiangqi_board.get(sq as usize).copied().unwrap_or(0);
                        let turn = st.side_to_move;
                        let cur_sel = sel_c.get();
                        if cur_sel >= 0 {
                            if cur_sel == sq {
                                sel_c.set(-1);
                            } else if pc != 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0)) {
                                sel_c.set(sq);
                            } else {
                                sel_c.set(-1);
                                send(ipc::GameActionRequest {
                                    action: "make_move".into(),
                                    from_sq: cur_sel,
                                    to_sq: sq,
                                    ..Default::default()
                                });
                            }
                        } else if pc != 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0)) {
                            sel_c.set(sq);
                        }
                        ba.queue_draw();
                    }
                }
            });
            board_area.add_controller(gesture);
        }

        // Control button bindings
        let bind_simple = |btn: &gtk4::Button, act: &'static str, gid: &'static str, int_arg: i32| {
            let send = send_action.clone();
            btn.connect_clicked(move |_| {
                send(ipc::GameActionRequest {
                    action: act.into(),
                    game_id: gid.into(),
                    int_arg,
                    ..Default::default()
                });
            });
        };
        bind_simple(&xq_btn, "select_game", "xiangqi", 0);
        bind_simple(&gm_btn, "select_game", "gomoku", 0);
        bind_simple(&mode_ai_btn, "set_mode", "", 0);
        bind_simple(&mode_local_btn, "set_mode", "", 1);
        bind_simple(&mode_online_btn, "set_mode", "", 2);
        bind_simple(&var0_btn, "set_variant", "", 0);
        bind_simple(&var1_btn, "set_variant", "", 1);
        bind_simple(&var2_btn, "set_variant", "", 2);
        bind_simple(&new_btn, "new_game", "", 0);
        bind_simple(&flip_btn, "flip_board", "", 0);
        bind_simple(&undo_btn, "undo", "", 0);
        bind_simple(&hint_btn, "request_hint", "", 0);
        bind_simple(&save_btn, "save_game", "", 0);
        bind_simple(&draw_btn, "offer_draw", "", 0);
        bind_simple(&resign_btn, "resign", "", 0);
        bind_simple(&post_chat_btn, "send_summary_to_chat", "", 0);

        {
            let st_c = state.clone();
            let send = send_action.clone();
            side_btn.connect_clicked(move |_| {
                let next = if st_c.borrow().human_side >= 0 { -1 } else { 1 };
                send(ipc::GameActionRequest {
                    action: "set_human_side".into(),
                    int_arg: next,
                    ..Default::default()
                });
            });
        }
        {
            let st_c = state.clone();
            let send = send_action.clone();
            lv_minus.connect_clicked(move |_| {
                let lv = (st_c.borrow().ai_level - 1).max(1);
                send(ipc::GameActionRequest {
                    action: "set_ai_level".into(),
                    int_arg: lv,
                    ..Default::default()
                });
            });
        }
        {
            let st_c = state.clone();
            let send = send_action.clone();
            lv_plus.connect_clicked(move |_| {
                let lv = (st_c.borrow().ai_level + 1).min(10);
                send(ipc::GameActionRequest {
                    action: "set_ai_level".into(),
                    int_arg: lv,
                    ..Default::default()
                });
            });
        }
        {
            let st_c = state.clone();
            let send = send_action.clone();
            auto_assist_btn.connect_clicked(move |_| {
                let next = !st_c.borrow().auto_assist;
                send(ipc::GameActionRequest {
                    action: "set_auto_assist".into(),
                    bool_arg: next,
                    ..Default::default()
                });
            });
        }
        {
            let tb = target_btn.clone();
            let cyc = cycle_target.clone();
            target_btn.connect_clicked(move |_| {
                let (_, lbl) = cyc();
                tb.set_label(&format!("🎯 {lbl}"));
            });
        }
        {
            let st_c = state.clone();
            let cur_t = current_target.clone();
            let send = send_action.clone();
            invite_btn.connect_clicked(move |_| {
                let (tid, _) = cur_t();
                let side = st_c.borrow().human_side;
                send(ipc::GameActionRequest {
                    action: "create_online_room".into(),
                    int_arg: side,
                    target_node_id: tid,
                    ..Default::default()
                });
            });
        }
        {
            let st_c = state.clone();
            let send = send_action.clone();
            leave_room_btn.connect_clicked(move |_| {
                let rid = st_c.borrow().active_room_id.clone();
                send(ipc::GameActionRequest {
                    action: "leave_online_room".into(),
                    text_arg: rid,
                    ..Default::default()
                });
            });
        }
        {
            let st_c = state.clone();
            let send = send_action.clone();
            review_start_btn.connect_clicked(move |_| {
                let act = if st_c.borrow().review_running {
                    "cancel_review"
                } else {
                    "start_review"
                };
                send(ipc::GameActionRequest {
                    action: act.into(),
                    ..Default::default()
                });
            });
        }

        Self {
            root_paned,
            chat_slot,
            state,
            selected_sq,
            accent_rgb,
            board_area,
            spark_area,
            turn_lbl,
            top_info_lbl,
            bot_info_lbl,
            notice_lbl,
            level_lbl,
            side_btn,
            auto_assist_btn,
            hint_btn,
            xq_btn,
            gm_btn,
            mode_ai_btn,
            mode_local_btn,
            mode_online_btn,
            var0_btn,
            var1_btn,
            var2_btn,
            online_bar,
            rooms_box,
            pending_box,
            assist_box,
            moves_box,
            review_box,
            saves_box,
            side_panel,
            target_btn,
            leave_room_btn,
            review_start_btn,
            review_prog_lbl,
            send_action,
        }
    }

    pub fn set_theme(&self, tok: ThemeTokens) {
        self.accent_rgb.set(tok.accent_rgb);
        self.board_area.queue_draw();
        self.spark_area.queue_draw();
    }

    pub fn apply_state(&self, st: ipc::GameStateSnapshot, s: &'static Strings) {
        let is_gomoku = st.active_game == "gomoku";
        *self.state.borrow_mut() = st.clone();
        self.selected_sq.set(-1);

        let set_active = |b: &gtk4::Button, on: bool| {
            if on {
                b.add_css_class("suggested-action");
            } else {
                b.remove_css_class("suggested-action");
            }
        };
        set_active(&self.xq_btn, !is_gomoku);
        set_active(&self.gm_btn, is_gomoku);
        set_active(&self.mode_ai_btn, st.play_mode == 0);
        set_active(&self.mode_local_btn, st.play_mode == 1);
        set_active(&self.mode_online_btn, st.play_mode == 2);

        if is_gomoku {
            self.var0_btn.set_label(s.gm_variant_freestyle);
            self.var1_btn.set_label(s.gm_variant_renju);
            self.var2_btn.set_visible(false);
            set_active(&self.var0_btn, st.variant == 0);
            set_active(&self.var1_btn, st.variant == 1);
            self.side_btn.set_label(if st.human_side >= 0 {
                s.game_side_black
            } else {
                s.game_side_white
            });
        } else {
            self.var0_btn.set_label(s.xq_variant_normal);
            self.var1_btn.set_label(s.xq_variant_semiblind);
            self.var2_btn.set_label(s.xq_variant_fullblind);
            self.var2_btn.set_visible(true);
            set_active(&self.var0_btn, st.variant == 0);
            set_active(&self.var1_btn, st.variant == 1);
            set_active(&self.var2_btn, st.variant == 2);
            self.side_btn.set_label(if st.human_side >= 0 {
                s.game_side_red
            } else {
                s.game_side_black
            });
        }

        self.level_lbl.set_text(&format!("Lv.{}", st.ai_level));
        set_active(&self.auto_assist_btn, st.auto_assist && st.assist_allowed);
        self.auto_assist_btn.set_sensitive(st.assist_allowed);
        self.hint_btn.set_sensitive(st.assist_allowed);

        let turn_txt = if st.is_over {
            format!("⚑ {}", st.reason)
        } else if st.thinking {
            format!("⏳ {}", s.game_thinking)
        } else if st.self_exposed {
            format!("⚠ {}", s.game_self_exposed_alert)
        } else if st.in_check {
            format!("⚡ {}", s.game_check_alert)
        } else if is_gomoku {
            if st.side_to_move > 0 { "● 黑方落子".into() } else { "○ 白方落子".into() }
        } else if st.side_to_move > 0 {
            "红方走棋".into()
        } else {
            "黑方走棋".into()
        };
        self.turn_lbl.set_text(&turn_txt);
        self.notice_lbl.set_text(&st.notice);

        let (top_info, bot_info) = if is_gomoku {
            let b = format!("● {} ({})", st.first_player_name, st.gomoku_black_count);
            let w = format!("○ {} ({})", st.second_player_name, st.gomoku_white_count);
            if st.flipped { (b, w) } else { (w, b) }
        } else {
            let r = format!(
                "红方 {} · 明 {} / 暗 {}",
                st.first_player_name, st.xiangqi_red_revealed, st.xiangqi_red_hidden
            );
            let b = format!(
                "黑方 {} · 明 {} / 暗 {}",
                st.second_player_name, st.xiangqi_black_revealed, st.xiangqi_black_hidden
            );
            if st.flipped { (r, b) } else { (b, r) }
        };
        self.top_info_lbl.set_text(&top_info);
        self.bot_info_lbl.set_text(&bot_info);

        // Online bar & rooms
        self.online_bar
            .set_visible(st.play_mode == 2 || !st.channel_rooms.is_empty());
        self.leave_room_btn
            .set_visible(!st.active_room_id.is_empty());
        clear_box(&self.rooms_box);
        for rm in st.channel_rooms.iter().take(4) {
            let card = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            let tag = gtk4::Label::new(Some(&format!(
                "{} {} vs {} ({})",
                if rm.game_id == "gomoku" { "五子棋" } else { "象棋" },
                if rm.first_player_name.is_empty() { "?" } else { &rm.first_player_name },
                if rm.second_player_name.is_empty() { "?" } else { &rm.second_player_name },
                rm.status_text
            )));
            let b_play = gtk4::Button::with_label(s.game_online_join);
            let b_watch = gtk4::Button::with_label(s.game_online_spectate);
            let rid1 = rm.room_id.clone();
            let send1 = self.send_action.clone();
            b_play.connect_clicked(move |_| {
                send1(ipc::GameActionRequest {
                    action: "join_online_room".into(),
                    text_arg: rid1.clone(),
                    int_arg: 1,
                    ..Default::default()
                });
            });
            let rid2 = rm.room_id.clone();
            let send2 = self.send_action.clone();
            b_watch.connect_clicked(move |_| {
                send2(ipc::GameActionRequest {
                    action: "join_online_room".into(),
                    text_arg: rid2.clone(),
                    int_arg: 0,
                    ..Default::default()
                });
            });
            card.append(&tag);
            card.append(&b_play);
            card.append(&b_watch);
            self.rooms_box.append(&card);
        }

        // Pending undo/draw banner
        clear_box(&self.pending_box);
        let my_side = if st.your_role == 1 { 1 } else if st.your_role == 2 { -1 } else { 0 };
        let mut show_pending = false;
        if my_side != 0 && st.pending_undo_from != 0 && st.pending_undo_from != my_side {
            show_pending = true;
            self.pending_box.append(&gtk4::Label::new(Some("对方请求悔棋")));
            let b_ok = gtk4::Button::with_label(s.game_accept);
            let b_no = gtk4::Button::with_label(s.game_decline);
            let s1 = self.send_action.clone();
            b_ok.connect_clicked(move |_| {
                s1(ipc::GameActionRequest { action: "respond_undo".into(), bool_arg: true, ..Default::default() });
            });
            let s2 = self.send_action.clone();
            b_no.connect_clicked(move |_| {
                s2(ipc::GameActionRequest { action: "respond_undo".into(), bool_arg: false, ..Default::default() });
            });
            self.pending_box.append(&b_ok);
            self.pending_box.append(&b_no);
        } else if my_side != 0 && st.pending_draw_from != 0 && st.pending_draw_from != my_side {
            show_pending = true;
            self.pending_box.append(&gtk4::Label::new(Some("对方提议和棋")));
            let b_ok = gtk4::Button::with_label(s.game_accept);
            let b_no = gtk4::Button::with_label(s.game_decline);
            let s1 = self.send_action.clone();
            b_ok.connect_clicked(move |_| {
                s1(ipc::GameActionRequest { action: "respond_draw".into(), bool_arg: true, ..Default::default() });
            });
            let s2 = self.send_action.clone();
            b_no.connect_clicked(move |_| {
                s2(ipc::GameActionRequest { action: "respond_draw".into(), bool_arg: false, ..Default::default() });
            });
            self.pending_box.append(&b_ok);
            self.pending_box.append(&b_no);
        }
        self.pending_box.set_visible(show_pending);

        // Rebuild Assist tab
        clear_box(&self.assist_box);
        if !st.assist_allowed {
            let lbl = gtk4::Label::new(Some(s.game_anti_cheat_locked));
            lbl.set_wrap(true);
            lbl.set_halign(gtk4::Align::Start);
            self.assist_box.append(&lbl);
        } else {
            let wr_pct = (st.first_win_rate.clamp(0.0, 1.0) * 100.0).round() as i32;
            let side1 = if is_gomoku { "黑方胜率" } else { "红方胜率" };
            let head = gtk4::Label::new(Some(&format!("{side1} {wr_pct}%  {}", st.advantage_text)));
            head.set_halign(gtk4::Align::Start);
            self.assist_box.append(&head);
            let pbar = gtk4::ProgressBar::new();
            pbar.set_fraction(st.first_win_rate.clamp(0.0, 1.0));
            self.assist_box.append(&pbar);
            let stats = gtk4::Label::new(Some(&format!(
                "辅助 Lv.{} · 深度 {:.1} · 世界 {} · {}ms",
                st.assist_level, st.eval_depth, st.eval_samples, st.eval_elapsed_ms
            )));
            stats.set_halign(gtk4::Align::Start);
            self.assist_box.append(&stats);
            let act_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
            let bh = gtk4::Button::with_label(s.game_hint);
            bh.add_css_class("suggested-action");
            let bp = gtk4::Button::with_label(s.game_play_best);
            let sh = self.send_action.clone();
            bh.connect_clicked(move |_| {
                sh(ipc::GameActionRequest { action: "request_hint".into(), ..Default::default() });
            });
            let sp = self.send_action.clone();
            bp.connect_clicked(move |_| {
                sp(ipc::GameActionRequest { action: "play_best_move".into(), ..Default::default() });
            });
            act_row.append(&bh);
            act_row.append(&bp);
            self.assist_box.append(&act_row);
            for (idx, c) in st.candidates.iter().take(5).enumerate() {
                let b = gtk4::Button::with_label(&format!(
                    "#{} {} ({:.0}%)",
                    idx + 1,
                    c.label,
                    c.win_rate * 100.0
                ));
                let fsq = c.from_sq;
                let tsq = c.to_sq;
                let sa = self.send_action.clone();
                b.connect_clicked(move |_| {
                    sa(ipc::GameActionRequest {
                        action: "make_move".into(),
                        from_sq: fsq,
                        to_sq: tsq,
                        ..Default::default()
                    });
                });
                self.assist_box.append(&b);
            }
            if !st.principal_variation.is_empty() {
                let pv_txt: String = st
                    .principal_variation
                    .iter()
                    .map(|p| if p.is_check { format!("{}⚡", p.label) } else { p.label.clone() })
                    .collect::<Vec<_>>()
                    .join(" → ");
                let pl = gtk4::Label::new(Some(&format!("后续推演（盲棋防剧透）：\n{pv_txt}")));
                pl.set_wrap(true);
                pl.set_halign(gtk4::Align::Start);
                self.assist_box.append(&pl);
            }
        }

        // Rebuild Moves tab
        clear_box(&self.moves_box);
        if st.review_cursor >= 0 {
            let bl = gtk4::Button::with_label(s.game_live_board);
            bl.add_css_class("suggested-action");
            let sa = self.send_action.clone();
            bl.connect_clicked(move |_| {
                sa(ipc::GameActionRequest { action: "set_review_cursor".into(), int_arg: -1, ..Default::default() });
            });
            self.moves_box.append(&bl);
        }
        if is_gomoku {
            for (i, m) in st.gomoku_moves.iter().enumerate() {
                let ply = (i + 1) as i32;
                let b = gtk4::Button::with_label(&format!("{}. {} {}", ply, if m.side > 0 { "●" } else { "○" }, m.coord));
                let sa = self.send_action.clone();
                b.connect_clicked(move |_| {
                    sa(ipc::GameActionRequest { action: "set_review_cursor".into(), int_arg: ply, ..Default::default() });
                });
                self.moves_box.append(&b);
            }
        } else {
            for (i, m) in st.xiangqi_moves.iter().enumerate() {
                let ply = (i + 1) as i32;
                let b = gtk4::Button::with_label(&format!("{}. {} {}", ply, if m.side > 0 { "红" } else { "黑" }, m.chinese_notation));
                let sa = self.send_action.clone();
                b.connect_clicked(move |_| {
                    sa(ipc::GameActionRequest { action: "set_review_cursor".into(), int_arg: ply, ..Default::default() });
                });
                self.moves_box.append(&b);
            }
        }

        // Rebuild Review tab
        self.review_start_btn.set_label(if st.review_running {
            s.game_cancel_review
        } else {
            s.game_start_review
        });
        if st.review_running {
            self.review_prog_lbl.set_text(&format!(
                "分析进度：{}/{}",
                st.review_done_plies, st.review_total_plies
            ));
        } else if let Some(ref rev) = st.review_summary {
            self.review_prog_lbl.set_text(&format!(
                "准确度 {}% · 好手 {} / 稳健 {} / 缓手 {} / 失误 {}",
                rev.accuracy_percent, rev.good_count, rev.ok_count, rev.inaccuracy_count, rev.blunder_count
            ));
        } else {
            self.review_prog_lbl.set_text("");
        }
        clear_box(&self.review_box);
        if let Some(ref rev) = st.review_summary {
            for p in &rev.plies {
                let (badge, _) = move_grade_badge(p.grade);
                let ply = p.ply_index;
                let b = gtk4::Button::with_label(&format!("{}. {}  [{}]", ply, p.move_label, badge));
                let sa = self.send_action.clone();
                b.connect_clicked(move |_| {
                    sa(ipc::GameActionRequest { action: "set_review_cursor".into(), int_arg: ply, ..Default::default() });
                });
                self.review_box.append(&b);
            }
        }

        // Rebuild Saves tab
        clear_box(&self.saves_box);
        let save_now_btn = gtk4::Button::with_label(s.game_save);
        save_now_btn.add_css_class("suggested-action");
        let ss = self.send_action.clone();
        save_now_btn.connect_clicked(move |_| {
            ss(ipc::GameActionRequest { action: "save_game".into(), ..Default::default() });
        });
        self.saves_box.append(&save_now_btn);
        for sv in &st.saves {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            let lbl = gtk4::Label::new(Some(&format!("{} (Lv.{}, {}步)", sv.title, sv.ai_level, sv.move_count)));
            lbl.set_hexpand(true);
            lbl.set_halign(gtk4::Align::Start);
            lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            let b_load = gtk4::Button::with_label(s.game_load);
            let b_del = gtk4::Button::with_label(s.delete);
            let id1 = sv.id.clone();
            let s1 = self.send_action.clone();
            b_load.connect_clicked(move |_| {
                s1(ipc::GameActionRequest { action: "load_save".into(), text_arg: id1.clone(), ..Default::default() });
            });
            let id2 = sv.id.clone();
            let s2 = self.send_action.clone();
            b_del.connect_clicked(move |_| {
                s2(ipc::GameActionRequest { action: "delete_save".into(), text_arg: id2.clone(), ..Default::default() });
            });
            row.append(&lbl);
            row.append(&b_load);
            row.append(&b_del);
            self.saves_box.append(&row);
        }

        self.board_area.queue_draw();
        self.spark_area.queue_draw();
    }
}

fn clear_box(b: &gtk4::Box) {
    while let Some(ch) = b.first_child() {
        b.remove(&ch);
    }
}

fn draw_xiangqi_cairo(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    st: &ipc::GameStateSnapshot,
    selected_sq: i32,
    accent_rgb: u32,
) {
    let cell = (w / 9.4).min(h / 10.4).max(16.0);
    let bw = cell * 8.0;
    let bh = cell * 9.0;
    let ox = (w - bw) * 0.5;
    let oy = (h - bh) * 0.5;
    let margin = cell * 0.58;

    set_rgb(cr, XQ_BOARD_FRAME_RGB);
    cr.rectangle(ox - margin - 4.0, oy - margin - 4.0, bw + (margin + 4.0) * 2.0, bh + (margin + 4.0) * 2.0);
    let _ = cr.fill();

    set_rgb(cr, XQ_BOARD_BG_RGB);
    cr.rectangle(ox - margin, oy - margin, bw + margin * 2.0, bh + margin * 2.0);
    let _ = cr.fill();

    set_rgb(cr, XQ_GRID_LINE_RGB);
    cr.set_line_width(2.0);
    cr.rectangle(ox, oy, bw, bh);
    let _ = cr.stroke();

    cr.set_line_width(1.2);
    for r in 0..10 {
        let y = oy + r as f64 * cell;
        cr.move_to(ox, y);
        cr.line_to(ox + bw, y);
    }
    for c in 0..9 {
        let x = ox + c as f64 * cell;
        if c == 0 || c == 8 {
            cr.move_to(x, oy);
            cr.line_to(x, oy + bh);
        } else {
            cr.move_to(x, oy);
            cr.line_to(x, oy + 4.0 * cell);
            cr.move_to(x, oy + 5.0 * cell);
            cr.line_to(x, oy + bh);
        }
    }
    for &(r0, r1) in &[(0.0, 2.0), (7.0, 9.0)] {
        cr.move_to(ox + 3.0 * cell, oy + r0 * cell);
        cr.line_to(ox + 5.0 * cell, oy + r1 * cell);
        cr.move_to(ox + 5.0 * cell, oy + r0 * cell);
        cr.line_to(ox + 3.0 * cell, oy + r1 * cell);
    }
    let _ = cr.stroke();

    // River labels
    set_rgb(cr, XQ_RIVER_TEXT_RGB);
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size((cell * 0.40).clamp(11.0, 22.0));
    let (l_txt, r_txt) = if st.flipped { ("汉 界", "楚 河") } else { ("楚 河", "汉 界") };
    draw_centered_text(cr, l_txt, ox + 2.0 * cell, oy + 4.5 * cell);
    draw_centered_text(cr, r_txt, ox + 6.0 * cell, oy + 4.5 * cell);

    // Last move highlights
    if let Some(last) = st.xiangqi_moves.last() {
        set_rgb(cr, XQ_LAST_MOVE_RGB);
        cr.set_line_width(2.2);
        for sq in [last.from_sq, last.to_sq] {
            if (0..90).contains(&sq) {
                let (vc, vr) = xq_sq_to_vis(sq as usize, st.flipped);
                let cx = ox + vc as f64 * cell;
                let cy = oy + vr as f64 * cell;
                let r = cell * 0.47;
                cr.rectangle(cx - r, cy - r, r * 2.0, r * 2.0);
                let _ = cr.stroke();
            }
        }
    }

    if (0..90).contains(&selected_sq) {
        let (vc, vr) = xq_sq_to_vis(selected_sq as usize, st.flipped);
        set_rgb(cr, XQ_SELECT_RING_RGB);
        cr.set_line_width(2.8);
        cr.arc(ox + vc as f64 * cell, oy + vr as f64 * cell, cell * 0.47, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
    }

    let pr = cell * 0.42;
    let font_sz = (cell * 0.46).clamp(11.0, 26.0);
    let corner_sz = (cell * 0.21).clamp(8.0, 12.0);
    for (sq, &pc) in st.xiangqi_board.iter().take(90).enumerate() {
        if pc == 0 {
            continue;
        }
        let (vc, vr) = xq_sq_to_vis(sq, st.flipped);
        let cx = ox + vc as f64 * cell;
        let cy = oy + vr as f64 * cell;
        let is_red = pc > 0;
        let is_hidden = pc.abs() < 10;

        cr.set_source_rgba(0.0, 0.0, 0.0, 0.30);
        cr.arc(cx + 1.2, cy + 1.8, pr, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();

        if is_hidden {
            set_rgb(cr, if is_red { XQ_PIECE_HIDDEN_RED_RGB } else { XQ_PIECE_HIDDEN_BLACK_RGB });
        } else {
            set_rgb(cr, XQ_PIECE_FILL_RGB);
        }
        cr.arc(cx, cy, pr, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();

        let ink = if is_hidden {
            0xF5EBD6
        } else if is_red {
            XQ_RED_INK_RGB
        } else {
            XQ_BLACK_INK_RGB
        };
        set_rgb(cr, ink);
        cr.set_line_width(1.8);
        cr.arc(cx, cy, pr, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
        set_rgba(cr, ink, 0.45);
        cr.set_line_width(1.0);
        cr.arc(cx, cy, pr * 0.84, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();

        set_rgb(cr, ink);
        cr.set_font_size(font_sz);
        draw_centered_text(cr, xq_piece_char(pc), cx, cy);

        if is_hidden {
            let badge = xq_slot_corner_char(sq, is_red);
            if !badge.is_empty() {
                cr.set_source_rgba(1.0, 0.92, 0.72, 0.92);
                cr.set_font_size(corner_sz);
                draw_centered_text(cr, badge, cx + pr * 0.48, cy - pr * 0.48);
            }
        }
    }

    if st.assist_allowed
        && let Some(best) = st.candidates.first()
        && (0..90).contains(&best.from_sq)
        && (0..90).contains(&best.to_sq)
    {
        let (fc, fr) = xq_sq_to_vis(best.from_sq as usize, st.flipped);
        let (tc, tr) = xq_sq_to_vis(best.to_sq as usize, st.flipped);
        let x0 = ox + fc as f64 * cell;
        let y0 = oy + fr as f64 * cell;
        let x1 = ox + tc as f64 * cell;
        let y1 = oy + tr as f64 * cell;
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = (dx * dx + dy * dy).sqrt();
        if len > 4.0 {
            let ux = dx / len;
            let uy = dy / len;
            let head = (cell * 0.30).clamp(10.0, 18.0);
            set_rgba(cr, if accent_rgb != 0 { accent_rgb } else { XQ_HINT_ARROW_RGB }, 0.85);
            cr.set_line_width((cell * 0.10).clamp(3.0, 6.0));
            cr.move_to(x0, y0);
            cr.line_to(x1 - ux * head * 0.7, y1 - uy * head * 0.7);
            let _ = cr.stroke();
            let px = -uy;
            let py = ux;
            cr.move_to(x1, y1);
            cr.line_to(x1 - ux * head + px * head * 0.52, y1 - uy * head + py * head * 0.52);
            cr.line_to(x1 - ux * head - px * head * 0.52, y1 - uy * head - py * head * 0.52);
            cr.close_path();
            let _ = cr.fill();
        }
    }
}

fn draw_gomoku_cairo(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    st: &ipc::GameStateSnapshot,
    accent_rgb: u32,
) {
    let side = w.min(h).max(80.0);
    let ox = (w - side) * 0.5;
    let oy = (h - side) * 0.5;
    let pad = side * 0.055;
    let cell = (side - pad * 2.0) / 14.0;
    let gx0 = ox + pad;
    let gy0 = oy + pad;
    let span = cell * 14.0;

    set_rgb(cr, GM_BOARD_BG_RGB);
    cr.rectangle(ox, oy, side, side);
    let _ = cr.fill();

    set_rgb(cr, GM_GRID_LINE_RGB);
    cr.set_line_width(1.1);
    for i in 0..15 {
        let d = i as f64 * cell;
        cr.move_to(gx0, gy0 + d);
        cr.line_to(gx0 + span, gy0 + d);
        cr.move_to(gx0 + d, gy0);
        cr.line_to(gx0 + d, gy0 + span);
    }
    let _ = cr.stroke();

    set_rgb(cr, GM_STAR_DOT_RGB);
    let sr = (cell * 0.12).clamp(2.5, 4.5);
    for &(sc, sr_row) in &GM_STAR_POINTS {
        cr.arc(gx0 + sc as f64 * cell, gy0 + sr_row as f64 * cell, sr, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }

    set_rgba(cr, GM_FORBIDDEN_RGB, 0.72);
    cr.set_line_width(1.6);
    let fr = cell * 0.20;
    for &fcell in &st.gomoku_forbidden_cells {
        if (0..225).contains(&fcell) {
            let (vc, vr) = gm_cell_to_vis(fcell as usize, st.flipped);
            let cx = gx0 + vc as f64 * cell;
            let cy = gy0 + vr as f64 * cell;
            cr.move_to(cx - fr, cy - fr);
            cr.line_to(cx + fr, cy + fr);
            cr.move_to(cx + fr, cy - fr);
            cr.line_to(cx - fr, cy + fr);
            let _ = cr.stroke();
        }
    }

    let stone_r = cell * 0.44;
    for (idx, &v) in st.gomoku_board.iter().take(225).enumerate() {
        if v == 0 {
            continue;
        }
        let (vc, vr) = gm_cell_to_vis(idx, st.flipped);
        let cx = gx0 + vc as f64 * cell;
        let cy = gy0 + vr as f64 * cell;
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.34);
        cr.arc(cx + 1.4, cy + 1.8, stone_r, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();

        if v > 0 {
            set_rgb(cr, 0x161619);
            cr.arc(cx, cy, stone_r, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
            cr.set_line_width(1.0);
            cr.arc(cx, cy, stone_r, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
            cr.arc(cx - stone_r * 0.28, cy - stone_r * 0.28, stone_r * 0.24, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        } else {
            set_rgb(cr, 0xF4F4F6);
            cr.arc(cx, cy, stone_r, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.28);
            cr.set_line_width(1.1);
            cr.arc(cx, cy, stone_r, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
        }
    }

    if let Some(last) = st.gomoku_moves.last()
        && (0..225).contains(&last.cell)
    {
        let (vc, vr) = gm_cell_to_vis(last.cell as usize, st.flipped);
        set_rgb(cr, XQ_LAST_MOVE_RGB);
        cr.arc(gx0 + vc as f64 * cell, gy0 + vr as f64 * cell, (cell * 0.14).clamp(3.0, 5.5), 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }

    if st.gomoku_winning_line.len() >= 2 {
        let first = st.gomoku_winning_line[0];
        let last = *st.gomoku_winning_line.last().unwrap();
        if (0..225).contains(&first) && (0..225).contains(&last) {
            let (c0, r0) = gm_cell_to_vis(first as usize, st.flipped);
            let (c1, r1) = gm_cell_to_vis(last as usize, st.flipped);
            set_rgb(cr, GM_WIN_LINE_RGB);
            cr.set_line_width((cell * 0.13).clamp(3.0, 5.5));
            cr.move_to(gx0 + c0 as f64 * cell, gy0 + r0 as f64 * cell);
            cr.line_to(gx0 + c1 as f64 * cell, gy0 + r1 as f64 * cell);
            let _ = cr.stroke();
        }
    }

    if st.assist_allowed
        && let Some(best) = st.candidates.first()
        && (0..225).contains(&best.to_sq)
    {
        let (vc, vr) = gm_cell_to_vis(best.to_sq as usize, st.flipped);
        set_rgb(cr, if accent_rgb != 0 { accent_rgb } else { XQ_HINT_ARROW_RGB });
        cr.set_line_width(2.4);
        cr.arc(gx0 + vc as f64 * cell, gy0 + vr as f64 * cell, stone_r * 0.85, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
    }
}

fn draw_centered_text(cr: &cairo::Context, text: &str, cx: f64, cy: f64) {
    if let Ok(ext) = cr.text_extents(text) {
        cr.move_to(cx - ext.width() * 0.5 - ext.x_bearing(), cy - ext.height() * 0.5 - ext.y_bearing());
        let _ = cr.show_text(text);
    }
}
