use serde::{Deserialize, Serialize};

/// User-selected language preference persisted in `ui-state.json`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LanguagePref {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "en-US")]
    EnUs,
    #[serde(rename = "zh-Hans")]
    ZhHans,
}

impl LanguagePref {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::EnUs => "en-US",
            Self::ZhHans => "zh-Hans",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s.trim() {
            "en-US" | "en" | "en_US" => Self::EnUs,
            "zh-Hans" | "zh-CN" | "zh_CN" => Self::ZhHans,
            _ => Self::Auto,
        }
    }

    pub fn resolve(self) -> Locale {
        match self {
            Self::Auto => detect_system_locale(),
            Self::EnUs => Locale::EnUs,
            Self::ZhHans => Locale::ZhHans,
        }
    }
}

/// Effective active UI locale. Native language is `en-US`; complete localization is provided for `zh-Hans`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    EnUs,
    ZhHans,
}

/// Detects the OS locale: defaults to `zh-Hans` ONLY when the system language is Simplified Chinese
/// (`zh-CN`, `zh-Hans`, `zh-SG`), and `en-US` in all other cases.
pub fn detect_system_locale() -> Locale {
    if let Some(tag) = raw_system_locale_tag()
        && is_simplified_chinese_tag(&tag)
    {
        return Locale::ZhHans;
    }
    Locale::EnUs
}

fn is_simplified_chinese_tag(raw: &str) -> bool {
    let lower = raw
        .split('.')
        .next()
        .unwrap_or(raw)
        .split('@')
        .next()
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    if lower.is_empty() {
        return false;
    }
    if lower.contains("hant")
        || lower.starts_with("zh-tw")
        || lower.starts_with("zh-hk")
        || lower.starts_with("zh-mo")
    {
        return false;
    }
    lower == "zh"
        || lower.starts_with("zh-hans")
        || lower.starts_with("zh-cn")
        || lower.starts_with("zh-sg")
}

fn raw_system_locale_tag() -> Option<String> {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(val) = std::env::var(var) {
            let first = val.split(':').next().unwrap_or("").trim();
            if !first.is_empty() && !first.eq_ignore_ascii_case("C") && !first.eq_ignore_ascii_case("POSIX") {
                return Some(first.to_string());
            }
        }
    }
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;
        let mut buf = [0u16; 85];
        // SAFETY: `buf` is valid writable UTF-16 buffer of length 85 (LOCALE_NAME_MAX_LENGTH).
        let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
        if len > 1 {
            let s = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

/// Complete localized string table (`en-US` native + `zh-Hans` complete translation).
#[derive(Clone, Copy, Debug)]
pub struct Strings {
    pub locale: Locale,
    // Window / Header
    pub connecting_daemon: &'static str,
    pub reconnecting: &'static str,
    pub connected: &'static str,
    pub offline: &'static str,
    pub not_connected: &'static str,
    pub reconnect: &'static str,
    pub refresh: &'static str,
    // Left pane
    pub channels: &'static str,
    pub new_channel_placeholder: &'static str,
    pub peers_header: &'static str,
    pub dial: &'static str,
    pub self_suffix: &'static str,
    pub role_full: &'static str,
    pub role_light: &'static str,
    pub init_cluster: &'static str,
    pub new_invite: &'static str,
    pub invite_output_placeholder: &'static str,
    pub invite_none: &'static str,
    pub invite_paste_placeholder: &'static str,
    pub join: &'static str,
    // Chat pane
    pub chat_header_suffix: &'static str,
    pub delete_channel_btn: &'static str,
    pub delete_channel_prompt_prefix: &'static str,
    pub keep_messages_general: &'static str,
    pub delete_messages: &'static str,
    pub cancel: &'static str,
    pub search_placeholder: &'static str,
    pub search: &'static str,
    pub composer_placeholder: &'static str,
    pub send: &'static str,
    pub save: &'static str,
    pub edit: &'static str,
    pub delete: &'static str,
    pub cancel_edit: &'static str,
    pub editing_prefix: &'static str,
    pub msg_deleted: &'static str,
    pub tag_deleted: &'static str,
    pub tag_edited: &'static str,
    // Context menus & Markdown
    pub menu_copy: &'static str,
    pub menu_copy_message: &'static str,
    pub menu_copy_code: &'static str,
    pub menu_cut: &'static str,
    pub menu_paste: &'static str,
    pub menu_select_all: &'static str,
    pub menu_undo: &'static str,
    pub menu_redo: &'static str,
    pub menu_toggle_timestamp: &'static str,
    pub code_copied: &'static str,
    pub text_copied: &'static str,
    pub jump_to_bottom: &'static str,
    // Right tabs
    pub tab_files: &'static str,
    pub tab_media: &'static str,
    pub tab_network: &'static str,
    pub tab_settings: &'static str,
    // Files tab
    pub files_header: &'static str,
    pub upload_placeholder: &'static str,
    pub upload: &'static str,
    pub fetch: &'static str,
    pub files_empty: &'static str,
    // Media tab
    pub voice_header: &'static str,
    pub voice_state_prefix: &'static str,
    pub voice_in_room: &'static str,
    pub voice_off: &'static str,
    pub mic_prefix: &'static str,
    pub mic_muted: &'static str,
    pub mic_live: &'static str,
    pub join_voice: &'static str,
    pub leave_voice: &'static str,
    pub mute: &'static str,
    pub unmute: &'static str,
    pub screen_header: &'static str,
    pub screen_idle: &'static str,
    pub screen_sharing: &'static str,
    pub screen_watching: &'static str,
    pub target_prefix: &'static str,
    pub target_all_peers: &'static str,
    pub switch_target: &'static str,
    pub bitrate_label: &'static str,
    pub fps_label: &'static str,
    pub start_screen_share: &'static str,
    pub stop_screen_share: &'static str,
    pub start_share_short: &'static str,
    pub stop_share_short: &'static str,
    pub watch_viewer: &'static str,
    pub request_pli: &'static str,
    // Network tab
    pub network_header: &'static str,
    pub auto_bind: &'static str,
    pub bind: &'static str,
    pub adapter_proxy_excluded: &'static str,
    pub adapter_up: &'static str,
    pub adapter_down: &'static str,
    // Settings tab
    pub settings_header: &'static str,
    pub language_label: &'static str,
    pub lang_auto: &'static str,
    pub lang_en_us: &'static str,
    pub lang_zh_hans: &'static str,
    pub settings_saved: &'static str,
    pub settings_notifications_note: &'static str,
    pub settings_shortcuts_note: &'static str,
    // Telemetry & Notifications
    pub telemetry_idle: &'static str,
    pub notify_new_message: &'static str,
    // Dual-mode layout & Share Center
    pub nav_chat: &'static str,
    pub nav_forza: &'static str,
    pub nav_share: &'static str,
    pub nav_settings: &'static str,
    pub share_center_header: &'static str,
    pub share_clipboard_reserved: &'static str,
    pub share_video_lib_reserved: &'static str,
    pub share_xiangqi_reserved: &'static str,
    pub reserved_phase2: &'static str,
    // Network Route Diagnostics (inside Settings)
    pub route_diag_header: &'static str,
    pub diagnose_routes: &'static str,
    pub route_healthy: &'static str,
    pub route_hijacked: &'static str,
    pub sing_box_exclude_label: &'static str,
    pub copy_snippet: &'static str,
    // Upgraded Voice Controls
    pub deafen: &'static str,
    pub undeafen: &'static str,
    pub ptt_mode: &'static str,
    pub ptt_hold: &'static str,
    pub master_volume: &'static str,
    pub vad_threshold: &'static str,
    pub voice_quality: &'static str,
    // Forza Dashboard
    pub forza_title: &'static str,
    pub forza_udp_start: &'static str,
    pub forza_udp_stop: &'static str,
    pub forza_demo_single: &'static str,
    pub forza_demo_dual: &'static str,
    pub forza_demo_stop: &'static str,
    pub forza_controls: &'static str,
    pub forza_send_report: &'static str,
    pub forza_hud: &'static str,
    pub forza_mirror_chat: &'static str,
    pub forza_single_view: &'static str,
    pub forza_dual_pk_view: &'static str,
    pub forza_reset_stats: &'static str,
    pub forza_units_metric: &'static str,
    pub forza_units_imperial: &'static str,
    pub forza_waiting_signal: &'static str,
    pub forza_waiting_hint: &'static str,
    pub forza_live: &'static str,
    pub forza_idle: &'static str,
    pub forza_tires: &'static str,
    pub forza_g_meter: &'static str,
    pub forza_track_map: &'static str,
    pub forza_speed_rpm_chart: &'static str,
    pub forza_attitude: &'static str,
    pub forza_dynamics: &'static str,
    pub forza_powertrain: &'static str,
    pub forza_pedals: &'static str,
    pub forza_top_speed: &'static str,
    pub forza_peak_g: &'static str,
    pub forza_best_lap: &'static str,
    pub forza_gap: &'static str,
    // Reply, Rename, Images, History Pagination & Forza Live Status
    pub reply: &'static str,
    pub replying_to: &'static str,
    pub cancel_reply: &'static str,
    pub load_older_messages: &'static str,
    pub send_image: &'static str,
    pub image_attached_prefix: &'static str,
    pub image_loading: &'static str,
    pub open_image: &'static str,
    pub display_name_label: &'static str,
    pub display_name_placeholder: &'static str,
    pub save_display_name: &'static str,
    pub display_name_saved: &'static str,
    pub forza_udp_ports_label: &'static str,
    pub forza_packets_label: &'static str,
    pub delete_file: &'static str,
    pub remove_peer: &'static str,
    pub paste_image_hint: &'static str,
    // Version & About (Settings)
    pub version_header: &'static str,
    pub gui_version_label: &'static str,
    pub core_version_label: &'static str,
    pub peer_mix_header: &'static str,
    pub peer_mix_empty: &'static str,
    pub forza_profile_label: &'static str,
    pub forza_csv_record: &'static str,
    pub forza_csv_stop: &'static str,
    pub forza_edit_car: &'static str,
    pub forza_edit_driver: &'static str,
    pub forza_auto_follow: &'static str,
    pub forza_swap_pk: &'static str,
    pub forza_apply_ports: &'static str,
}

pub const EN_US: Strings = Strings {
    locale: Locale::EnUs,
    connecting_daemon: "Connecting to wireloomd...",
    reconnecting: "Reconnecting...",
    connected: "Connected",
    offline: "Offline",
    not_connected: "Not connected",
    reconnect: "Reconnect",
    refresh: "Refresh",
    channels: "Channels",
    new_channel_placeholder: "new-channel",
    peers_header: "Peers (WireGuard / PEX)",
    dial: "Dial",
    self_suffix: "(self)",
    role_full: "FULL",
    role_light: "LIGHT",
    init_cluster: "Init Cluster",
    new_invite: "New Invite",
    invite_output_placeholder: "Generated wl1:... invite",
    invite_none: "Invite: (none)",
    invite_paste_placeholder: "Paste wl1:... invite",
    join: "Join",
    chat_header_suffix: "Local-First OpLog Chat",
    delete_channel_btn: "Delete #ch",
    delete_channel_prompt_prefix: "Delete",
    keep_messages_general: "Keep -> #general",
    delete_messages: "Delete Messages",
    cancel: "Cancel",
    search_placeholder: "Search messages (FTS5)...",
    search: "Search",
    composer_placeholder: "Write a message (Enter to send, Shift+Enter for newline, Markdown supported)...",
    send: "Send",
    save: "Save",
    edit: "Edit",
    delete: "Delete",
    cancel_edit: "Cancel Edit",
    editing_prefix: "Editing message",
    msg_deleted: "<deleted>",
    tag_deleted: "[deleted]",
    tag_edited: "(edited)",
    menu_copy: "Copy",
    menu_copy_message: "Copy Message",
    menu_copy_code: "Copy Code",
    menu_cut: "Cut",
    menu_paste: "Paste",
    menu_select_all: "Select All",
    menu_undo: "Undo",
    menu_redo: "Redo",
    menu_toggle_timestamp: "Toggle Full Timestamp",
    code_copied: "Code copied to clipboard",
    text_copied: "Copied to clipboard",
    jump_to_bottom: "Jump to latest",
    tab_files: "Files",
    tab_media: "Media",
    tab_network: "Network",
    tab_settings: "Settings",
    files_header: "Mini ChunkStore (BLAKE3 / RF=2)",
    upload_placeholder: "Local file path to upload...",
    upload: "Upload",
    fetch: "Fetch",
    files_empty: "No files yet. Enter a local file path above to chunk and share.",
    voice_header: "Opus Voice (P0 DSCP EF)",
    voice_state_prefix: "State",
    voice_in_room: "IN ROOM",
    voice_off: "OFF",
    mic_prefix: "Mic",
    mic_muted: "MUTED",
    mic_live: "LIVE",
    join_voice: "Join Voice",
    leave_voice: "Leave Voice",
    mute: "Mute",
    unmute: "Unmute",
    screen_header: "50 Mbps Screen Share (1408 MTU + RS-FEC)",
    screen_idle: "IDLE",
    screen_sharing: "SHARING",
    screen_watching: "WATCHING",
    target_prefix: "Target",
    target_all_peers: "All Peers (on-demand Watch)",
    switch_target: "Switch Target",
    bitrate_label: "Bitrate:",
    fps_label: "FPS:",
    start_screen_share: "Start Screen Share",
    stop_screen_share: "Stop Screen Share",
    start_share_short: "Start Share",
    stop_share_short: "Stop Share",
    watch_viewer: "Watch (Viewer)",
    request_pli: "Request PLI",
    network_header: "WireGuard & Adapter Classifier",
    auto_bind: "Auto",
    bind: "Bind",
    adapter_proxy_excluded: "ProxyTun (EXCLUDED)",
    adapter_up: "UP",
    adapter_down: "DOWN",
    settings_header: "Settings",
    language_label: "Interface Language",
    lang_auto: "Follow System (Auto)",
    lang_en_us: "English (en-US)",
    lang_zh_hans: "简体中文 (zh-Hans)",
    settings_saved: "Settings saved",
    settings_notifications_note: "Notifications use native OS APIs only (system sounds & focus mode apply).",
    settings_shortcuts_note: "Chat: Enter sends, Shift+Enter inserts newline, click timestamp to toggle full date/time.",
    telemetry_idle: "Telemetry: Idle",
    notify_new_message: "New message",
    nav_chat: "Chat",
    nav_forza: "Forza",
    nav_share: "Share Center",
    nav_settings: "Settings",
    share_center_header: "Share Center",
    share_clipboard_reserved: "Cross-Device Clipboard (Douyin + MPV)",
    share_video_lib_reserved: "Local Video Library (Jellyfin-style)",
    share_xiangqi_reserved: "Chinese Chess / Jieqi",
    reserved_phase2: "Reserved for upcoming release",
    route_diag_header: "Route Health & sing-box Bypass",
    diagnose_routes: "Diagnose Routes",
    route_healthy: "Healthy",
    route_hijacked: "Hijacked by ProxyTun",
    sing_box_exclude_label: "sing-box route_exclude_address snippet:",
    copy_snippet: "Copy Snippet",
    deafen: "Deafen",
    undeafen: "Undeafen",
    ptt_mode: "PTT Mode",
    ptt_hold: "Hold to Talk",
    master_volume: "Master Vol",
    vad_threshold: "VAD Threshold",
    voice_quality: "Quality",
    forza_title: "Forza Telemetry",
    forza_udp_start: "Listen UDP",
    forza_udp_stop: "Stop UDP",
    forza_demo_single: "Demo",
    forza_demo_dual: "Demo PK",
    forza_demo_stop: "Stop Demo",
    forza_controls: "Controls",
    forza_send_report: "Report",
    forza_hud: "HUD",
    forza_mirror_chat: "Mirror",
    forza_single_view: "Single",
    forza_dual_pk_view: "Dual PK",
    forza_reset_stats: "Reset",
    forza_units_metric: "km/h",
    forza_units_imperial: "mph",
    forza_waiting_signal: "Forza Telemetry Idle (0% CPU)",
    forza_waiting_hint: "Start UDP listener (5300/5555) or launch a 60/120/144/240 Hz Demo to activate native display VSync.",
    forza_live: "LIVE",
    forza_idle: "IDLE",
    forza_tires: "Tires (Temp / Slip / Susp)",
    forza_g_meter: "G-Force Radar",
    forza_track_map: "Track Map",
    forza_speed_rpm_chart: "Speed / RPM Trace",
    forza_attitude: "Attitude",
    forza_dynamics: "Dynamics",
    forza_powertrain: "Powertrain",
    forza_pedals: "Steer & Pedals",
    forza_top_speed: "Top",
    forza_peak_g: "Peak G",
    forza_best_lap: "Best Lap",
    forza_gap: "Gap",
    reply: "Reply",
    replying_to: "Replying to",
    cancel_reply: "Cancel Reply",
    load_older_messages: "Load older messages",
    send_image: "Image",
    image_attached_prefix: "Image attached",
    image_loading: "Loading image...",
    open_image: "Open Image",
    display_name_label: "Display Name",
    display_name_placeholder: "Enter new display name...",
    save_display_name: "Save Name",
    display_name_saved: "Display name updated",
    forza_udp_ports_label: "UDP Ports",
    forza_packets_label: "Packets",
    delete_file: "Delete",
    remove_peer: "Remove",
    paste_image_hint: "Image / Ctrl+V",
    version_header: "About & Versions",
    gui_version_label: "GUI",
    core_version_label: "Core",
    peer_mix_header: "Per-Peer Volume Mix",
    peer_mix_empty: "No remote peers yet",
    forza_profile_label: "Profile",
    forza_csv_record: "CSV Rec",
    forza_csv_stop: "Stop CSV",
    forza_edit_car: "Car Name",
    forza_edit_driver: "Driver Alias",
    forza_auto_follow: "Auto Follow",
    forza_swap_pk: "Swap A/B",
    forza_apply_ports: "Apply",
};

pub const ZH_HANS: Strings = Strings {
    locale: Locale::ZhHans,
    connecting_daemon: "正在连接 wireloomd...",
    reconnecting: "正在重新连接...",
    connected: "已连接",
    offline: "离线",
    not_connected: "未连接",
    reconnect: "重连",
    refresh: "刷新",
    channels: "频道",
    new_channel_placeholder: "新建频道名",
    peers_header: "节点 (WireGuard / PEX)",
    dial: "拨号重连",
    self_suffix: "（本机）",
    role_full: "完整节点",
    role_light: "轻节点",
    init_cluster: "初始化集群",
    new_invite: "生成邀请码",
    invite_output_placeholder: "生成的 wl1:... 邀请码",
    invite_none: "邀请码：（无）",
    invite_paste_placeholder: "粘贴 wl1:... 邀请码",
    join: "加入",
    chat_header_suffix: "本地优先 OpLog 聊天",
    delete_channel_btn: "删除频道",
    delete_channel_prompt_prefix: "确认删除频道",
    keep_messages_general: "保留消息到 #general",
    delete_messages: "同时删除消息",
    cancel: "取消",
    search_placeholder: "全文检索消息 (FTS5)...",
    search: "搜索",
    composer_placeholder: "输入消息（Enter 发送，Shift+Enter 换行，支持 Markdown 代码块）...",
    send: "发送",
    save: "保存",
    edit: "编辑",
    delete: "删除",
    cancel_edit: "取消编辑",
    editing_prefix: "正在编辑消息",
    msg_deleted: "<已删除>",
    tag_deleted: "[已删除]",
    tag_edited: "（已编辑）",
    menu_copy: "复制",
    menu_copy_message: "复制消息",
    menu_copy_code: "复制代码",
    menu_cut: "剪切",
    menu_paste: "粘贴",
    menu_select_all: "全选",
    menu_undo: "撤销",
    menu_redo: "重做",
    menu_toggle_timestamp: "切换完整时间",
    code_copied: "代码已复制到剪贴板",
    text_copied: "已复制到剪贴板",
    jump_to_bottom: "跳转到底部",
    tab_files: "文件",
    tab_media: "音视频",
    tab_network: "网络",
    tab_settings: "设置",
    files_header: "分布式分块存储 (BLAKE3 / RF=2)",
    upload_placeholder: "输入本地文件路径上传...",
    upload: "上传",
    fetch: "拉取",
    files_empty: "暂无文件。在上方输入本地文件路径即可分块共享。",
    voice_header: "Opus 语音 (P0 DSCP EF)",
    voice_state_prefix: "状态",
    voice_in_room: "通话中",
    voice_off: "未加入",
    mic_prefix: "麦克风",
    mic_muted: "已静音",
    mic_live: "已开启",
    join_voice: "加入语音",
    leave_voice: "退出语音",
    mute: "静音",
    unmute: "取消静音",
    screen_header: "50 Mbps 屏幕共享 (1408 MTU + RS-FEC)",
    screen_idle: "空闲",
    screen_sharing: "共享中",
    screen_watching: "观看中",
    target_prefix: "目标",
    target_all_peers: "所有节点（按需观看）",
    switch_target: "切换目标",
    bitrate_label: "码率：",
    fps_label: "帧率：",
    start_screen_share: "开始屏幕共享",
    stop_screen_share: "停止屏幕共享",
    start_share_short: "开始共享",
    stop_share_short: "停止共享",
    watch_viewer: "观看画面",
    request_pli: "请求关键帧",
    network_header: "WireGuard 与网卡分类",
    auto_bind: "自动",
    bind: "绑定",
    adapter_proxy_excluded: "代理虚拟网卡（已排除）",
    adapter_up: "启用",
    adapter_down: "未启用",
    settings_header: "设置",
    language_label: "界面语言",
    lang_auto: "跟随系统（自动）",
    lang_en_us: "English (en-US)",
    lang_zh_hans: "简体中文 (zh-Hans)",
    settings_saved: "设置已保存",
    settings_notifications_note: "消息通知仅通过系统原生通知接口推送（遵循系统提示音与勿扰设置）。",
    settings_shortcuts_note: "聊天快捷键：Enter 发送，Shift+Enter 换行，点击消息时间切换完整时间戳。",
    telemetry_idle: "遥测：空闲",
    notify_new_message: "新消息",
    nav_chat: "聊天",
    nav_forza: "Forza",
    nav_share: "共享中心",
    nav_settings: "设置",
    share_center_header: "共享中心",
    share_clipboard_reserved: "跨设备剪贴板（抖音直播流 + MPV）",
    share_video_lib_reserved: "本地视频库（仿 Jellyfin）",
    share_xiangqi_reserved: "中国象棋 / 揭棋",
    reserved_phase2: "已预留扩展入口（后续版本启用）",
    route_diag_header: "路由健康诊断与 sing-box 旁路规则",
    diagnose_routes: "诊断路由",
    route_healthy: "正常",
    route_hijacked: "被代理 TUN 劫持",
    sing_box_exclude_label: "sing-box route_exclude_address 片段：",
    copy_snippet: "复制片段",
    deafen: "关闭听筒",
    undeafen: "开启听筒",
    ptt_mode: "按键说话",
    ptt_hold: "按住说话",
    master_volume: "总音量",
    vad_threshold: "VAD 门限",
    voice_quality: "音质档位",
    forza_title: "Forza 遥测监测",
    forza_udp_start: "监听 UDP",
    forza_udp_stop: "停止监听",
    forza_demo_single: "单车 Demo",
    forza_demo_dual: "双车 PK",
    forza_demo_stop: "停止 Demo",
    forza_controls: "控制",
    forza_send_report: "发战报",
    forza_hud: "HUD",
    forza_mirror_chat: "镜像",
    forza_single_view: "单车",
    forza_dual_pk_view: "双车 PK",
    forza_reset_stats: "重置",
    forza_units_metric: "km/h",
    forza_units_imperial: "mph",
    forza_waiting_signal: "Forza 遥测空闲中（0% CPU）",
    forza_waiting_hint: "点击监听 UDP（5300/5555）或启动 60/120/144/240 Hz Demo，即可按屏幕真实 VSync 动态刷新。",
    forza_live: "实时",
    forza_idle: "空闲",
    forza_tires: "四轮（温度 / 滑移 / 悬架）",
    forza_g_meter: "G 力雷达",
    forza_track_map: "赛道轨迹",
    forza_speed_rpm_chart: "速度 / 转速曲线",
    forza_attitude: "车身姿态",
    forza_dynamics: "动态状态",
    forza_powertrain: "动力总成",
    forza_pedals: "转向与踏板",
    forza_top_speed: "极速",
    forza_peak_g: "峰值 G",
    forza_best_lap: "最佳圈速",
    forza_gap: "间距",
    reply: "回复",
    replying_to: "正在回复",
    cancel_reply: "取消回复",
    load_older_messages: "加载更早消息",
    send_image: "发图片",
    image_attached_prefix: "已附加图片",
    image_loading: "正在同步图片...",
    open_image: "查看原图",
    display_name_label: "节点昵称",
    display_name_placeholder: "输入新的显示名称...",
    save_display_name: "修改名字",
    display_name_saved: "名字已修改并广播",
    forza_udp_ports_label: "UDP 端口",
    forza_packets_label: "已收包",
    delete_file: "删除",
    remove_peer: "删除节点",
    paste_image_hint: "图片 / Ctrl+V",
    version_header: "关于与版本",
    gui_version_label: "客户端",
    core_version_label: "核心服务",
    peer_mix_header: "成员独立混音",
    peer_mix_empty: "暂无远端节点",
    forza_profile_label: "游戏",
    forza_csv_record: "CSV 录制",
    forza_csv_stop: "停止录制",
    forza_edit_car: "改车型名",
    forza_edit_driver: "改车手名",
    forza_auto_follow: "自动跟随",
    forza_swap_pk: "互换 A/B",
    forza_apply_ports: "应用",
};

impl Strings {
    pub fn for_locale(locale: Locale) -> &'static Strings {
        match locale {
            Locale::EnUs => &EN_US,
            Locale::ZhHans => &ZH_HANS,
        }
    }

    pub fn for_pref(pref: LanguagePref) -> &'static Strings {
        Self::for_locale(pref.resolve())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplified_chinese_locale_detection_rules() {
        assert!(is_simplified_chinese_tag("zh_CN.UTF-8"));
        assert!(is_simplified_chinese_tag("zh-Hans-CN"));
        assert!(is_simplified_chinese_tag("zh_SG.UTF-8"));
        assert!(!is_simplified_chinese_tag("zh_TW.UTF-8"));
        assert!(!is_simplified_chinese_tag("zh-Hant-HK"));
        assert!(!is_simplified_chinese_tag("en_US.UTF-8"));
        assert!(!is_simplified_chinese_tag("ja_JP.UTF-8"));
    }
}
