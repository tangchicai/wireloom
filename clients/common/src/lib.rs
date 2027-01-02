pub mod forza_shm;
pub mod games_ui;
pub mod i18n;
pub mod markdown;
pub mod media_picker;
pub mod menu_spec;
pub mod notify;
pub mod state;
pub mod theme;
pub mod time_fmt;

pub const UI_BUILD_VERSION: &str = env!("WIRELOOM_BUILD_VERSION");
pub const UI_GIT_SHA: &str = env!("WIRELOOM_GIT_SHA");
/// Pre-rendered 64x64 RGBA bytes of `packaging/linux/icons/wireloom.svg` for native window icons.
pub const APP_ICON_RGBA_64: &[u8] = include_bytes!("../assets/wireloom-icon-64.rgba");
pub const APP_ICON_PNG_64: &[u8] = include_bytes!("../assets/wireloom-icon-64.png");
pub const APP_ICON_DIM: u32 = 64;

/// Optically centered 16x16 SVG vector icons for topbar controls & CSD window buttons
/// (avoids cross-platform font baseline drift across CJK/Latin fonts).
pub mod icons {
    pub const WIN_MINIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none"><path d="M3.5 8H12.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/></svg>"#;
    pub const WIN_MAXIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none"><rect x="3.5" y="3.5" width="9" height="9" rx="1.2" stroke="currentColor" stroke-width="1.3"/></svg>"#;
    pub const WIN_RESTORE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none"><rect x="3" y="5" width="7.5" height="7.5" rx="1.1" stroke="currentColor" stroke-width="1.25"/><path d="M5.5 5V3.8C5.5 3.36 5.86 3 6.3 3H12.2C12.64 3 13 3.36 13 3.8V9.7C13 10.14 12.64 10.5 12.2 10.5H10.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/></svg>"#;
    pub const WIN_CLOSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none"><path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>"#;
    pub const CHEVRON_DOWN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12" fill="none"><path d="M3 4.5L6 7.5L9 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
    pub const MORE_DOTS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><circle cx="3.5" cy="8" r="1.2"/><circle cx="8" cy="8" r="1.2"/><circle cx="12.5" cy="8" r="1.2"/></svg>"#;
    pub const PANE_LEFT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none"><rect x="2.2" y="2.7" width="11.6" height="10.6" rx="1.6" stroke="currentColor" stroke-width="1.25"/><path d="M6.2 3.2V12.8" stroke="currentColor" stroke-width="1.25"/></svg>"#;
    pub const PANE_RIGHT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none"><rect x="2.2" y="2.7" width="11.6" height="10.6" rx="1.6" stroke="currentColor" stroke-width="1.25"/><path d="M9.8 3.2V12.8" stroke="currentColor" stroke-width="1.25"/></svg>"#;
}

pub use forza_shm::{
    ForzaHudLaunchOptions, RefreshRateMeter, format_lap_time, resolve_viewer_binary,
    spawn_forza_hud_process, spawn_forza_hud_process_with_options, spawn_screen_viewer_process,
    spawn_screen_viewer_process_with_exit, tire_temp_rgb,
};
pub use i18n::{LanguagePref, Locale, Strings, detect_system_locale};
pub use markdown::{
    CodeToken, CodeTokenKind, MdBlock, MdSpan, code_to_pango, parse_markdown, spans_to_pango,
    spans_to_plain, tokenize_code,
};
pub use media_picker::{
    ALBUM_GAP_PX, ALBUM_MAX_VISIBLE_TILES, ALBUM_MAX_WIDTH_PX, ALBUM_RADIUS_PX, AlbumRowSpec,
    MAX_PENDING_ATTACHMENTS, compute_album_rows, extract_file_path_from_text,
    extract_file_paths_from_text, extract_image_path_from_text, is_likely_image_path,
    open_file_native, open_url_native, pick_any_file, pick_any_files, pick_image_file,
    read_clipboard_image_to_file, save_clipboard_image_bytes, save_file_as_native,
};
pub use menu_spec::{
    CoreIpcSpec, LayoutSpec, MenuItemSpec, MenuSchema, MenuZone, find_menu_item, menu_item_label,
    menu_items_for_parent, menu_schema,
};
pub use notify::OsNotifier;
pub use state::{
    ChannelScrollState, DEFAULT_FORZA_SPLIT_RATIO, DEFAULT_LEFT_CHANNELS_HEIGHT,
    DEFAULT_LEFT_PANE_WIDTH, DEFAULT_RIGHT_PANE_WIDTH, DEFAULT_WINDOW_HEIGHT,
    DEFAULT_WINDOW_WIDTH, MAX_FORZA_SPLIT_RATIO, MAX_LEFT_CHANNELS_HEIGHT, MAX_LEFT_PANE_WIDTH,
    MAX_RIGHT_PANE_WIDTH, MAX_WINDOW_HEIGHT, MAX_WINDOW_WIDTH, MIN_FORZA_SPLIT_RATIO,
    MIN_LEFT_CHANNELS_HEIGHT, MIN_LEFT_PANE_WIDTH, MIN_RIGHT_PANE_WIDTH, MIN_WINDOW_HEIGHT,
    MIN_WINDOW_WIDTH, UiState, WindowState, current_platform_tag, enumerate_monitor_work_areas,
    resolve_window_bounds, window_state_key,
};
pub use theme::{
    ACCENT_PRESETS, AVATAR_PALETTE, AccentPreset, CONTRAST_FG_ON_DARK, CONTRAST_FG_ON_LIGHT,
    CONTRAST_FG_SECONDARY_ON_DARK, CONTRAST_FG_SECONDARY_ON_LIGHT, CONTRAST_LUMA_THRESHOLD,
    DEFAULT_ACCENT_HEX, MD_CODE_BG, MD_CODE_BORDER, MD_INLINE_CODE_BG, MD_INLINE_CODE_FG,
    MD_LINK_FG, MD_QUOTE_BAR, MD_QUOTE_BG, MD_QUOTE_FG, MD_SYN_COMMENT, MD_SYN_FUNCTION,
    MD_SYN_KEYWORD, MD_SYN_NUMBER, MD_SYN_PLAIN, MD_SYN_STRING, MD_SYN_TYPE, OBSIDIAN_BADGE_BG,
    OBSIDIAN_BADGE_TEXT, OBSIDIAN_L0, OBSIDIAN_L1, OBSIDIAN_L2, OBSIDIAN_L3, OBSIDIAN_L3_HOVER,
    OBSIDIAN_TEXT_MUTED, OBSIDIAN_TEXT_PRIMARY, OBSIDIAN_TEXT_SECONDARY, SEMANTIC_CONNECTED,
    SEMANTIC_DANGER, SEMANTIC_DANGER_HOVER, SEMANTIC_DISCONNECTED, SEMANTIC_WARNING, ThemeTokens,
    avatar_bg_rgb, avatar_fg_rgb, contrast_fg_rgb, contrast_secondary_fg_rgb, is_light_bg,
    mix_linear_rgb, normalize_accent_hex, parse_hex_rgb, perceived_luma,
};
pub use time_fmt::{format_date_pill, format_full_time, format_short_time, local_date_key};
