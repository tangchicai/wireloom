pub mod forza_shm;
pub mod i18n;
pub mod markdown;
pub mod media_picker;
pub mod notify;
pub mod state;
pub mod time_fmt;

pub const UI_BUILD_VERSION: &str = env!("WIRELOOM_BUILD_VERSION");
pub const UI_GIT_SHA: &str = env!("WIRELOOM_GIT_SHA");

pub use forza_shm::{
    RefreshRateMeter, format_lap_time, spawn_forza_hud_process, tire_temp_rgb,
};
pub use i18n::{LanguagePref, Locale, Strings, detect_system_locale};
pub use markdown::{MdBlock, MdSpan, parse_markdown, spans_to_pango, spans_to_plain};
pub use media_picker::{
    extract_image_path_from_text, open_file_native, open_url_native, pick_image_file,
    read_clipboard_image_to_file, save_clipboard_image_bytes,
};
pub use notify::OsNotifier;
pub use state::{ChannelScrollState, UiState};
pub use time_fmt::{format_date_pill, format_full_time, format_short_time, local_date_key};
