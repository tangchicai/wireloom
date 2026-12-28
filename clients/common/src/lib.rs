pub mod forza_shm;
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

pub use forza_shm::{
    ForzaHudLaunchOptions, RefreshRateMeter, format_lap_time, resolve_viewer_binary,
    spawn_forza_hud_process, spawn_forza_hud_process_with_options, spawn_screen_viewer_process,
    tire_temp_rgb,
};
pub use i18n::{LanguagePref, Locale, Strings, detect_system_locale};
pub use markdown::{MdBlock, MdSpan, parse_markdown, spans_to_pango, spans_to_plain};
pub use media_picker::{
    extract_file_path_from_text, extract_image_path_from_text, open_file_native, open_url_native,
    pick_any_file, pick_image_file, read_clipboard_image_to_file, save_clipboard_image_bytes,
};
pub use menu_spec::{
    CoreIpcSpec, LayoutSpec, MenuItemSpec, MenuSchema, MenuZone, find_menu_item, menu_item_label,
    menu_items_for_parent, menu_schema,
};
pub use notify::OsNotifier;
pub use state::{
    ChannelScrollState, DEFAULT_FORZA_SPLIT_RATIO, DEFAULT_LEFT_CHANNELS_HEIGHT,
    DEFAULT_LEFT_PANE_WIDTH, DEFAULT_RIGHT_PANE_WIDTH, MAX_FORZA_SPLIT_RATIO,
    MAX_LEFT_CHANNELS_HEIGHT, MAX_LEFT_PANE_WIDTH, MAX_RIGHT_PANE_WIDTH, MIN_FORZA_SPLIT_RATIO,
    MIN_LEFT_CHANNELS_HEIGHT, MIN_LEFT_PANE_WIDTH, MIN_RIGHT_PANE_WIDTH, UiState,
};
pub use theme::{
    ACCENT_PRESETS, AccentPreset, DEFAULT_ACCENT_HEX, ThemeTokens, normalize_accent_hex,
    parse_hex_rgb,
};
pub use time_fmt::{format_date_pill, format_full_time, format_short_time, local_date_key};
