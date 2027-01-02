use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::i18n::LanguagePref;

pub const DEFAULT_LEFT_PANE_WIDTH: f32 = 250.0;
pub const MIN_LEFT_PANE_WIDTH: f32 = 150.0;
pub const MAX_LEFT_PANE_WIDTH: f32 = 380.0;

pub const DEFAULT_LEFT_CHANNELS_HEIGHT: f32 = 150.0;
pub const MIN_LEFT_CHANNELS_HEIGHT: f32 = 90.0;
pub const MAX_LEFT_CHANNELS_HEIGHT: f32 = 360.0;

pub const DEFAULT_RIGHT_PANE_WIDTH: f32 = 330.0;
pub const MIN_RIGHT_PANE_WIDTH: f32 = 280.0;
pub const MAX_RIGHT_PANE_WIDTH: f32 = 480.0;

pub const DEFAULT_FORZA_SPLIT_RATIO: f32 = 0.66;
pub const MIN_FORZA_SPLIT_RATIO: f32 = 0.40;
pub const MAX_FORZA_SPLIT_RATIO: f32 = 0.78;

pub const DEFAULT_VOICE_MASTER_VOLUME: f32 = 1.0;
pub const DEFAULT_VOICE_VAD_THRESHOLD_DB: f32 = -45.0;
pub const DEFAULT_FORZA_HUD_OPACITY: f32 = 0.85;

/// Per-channel saved scroll state (Telegram Desktop behavior).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChannelScrollState {
    pub at_bottom: bool,
    /// Relative vertical scroll fraction in `0.0..=1.0` (1.0 = bottom).
    pub fraction: f32,
    /// Optional hex event_id of the topmost visible message when scrolled up.
    #[serde(default)]
    pub anchor_event_id: String,
}

/// Local UI preferences persisted atomically ONLY on genuine user interaction
/// (language switch, channel switch after scrolling, drag end, or clean exit) — NEVER on idle timers.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiState {
    #[serde(default)]
    pub language: LanguagePref,
    #[serde(default)]
    pub channel_scroll: HashMap<String, ChannelScrollState>,
    #[serde(default = "default_left_pane_width")]
    pub left_pane_width: f32,
    #[serde(default = "default_left_channels_height")]
    pub left_channels_height: f32,
    #[serde(default = "default_right_pane_width")]
    pub right_pane_width: f32,
    #[serde(default)]
    pub left_pane_collapsed: bool,
    #[serde(default)]
    pub right_pane_collapsed: bool,
    #[serde(default)]
    pub forza_chat_mirrored: bool,
    #[serde(default = "default_forza_split_ratio")]
    pub forza_split_ratio: f32,
    #[serde(default = "default_voice_preset")]
    pub voice_quality_preset: String,
    #[serde(default = "default_master_volume")]
    pub voice_master_volume: f32,
    #[serde(default = "default_vad_threshold_db")]
    pub voice_vad_threshold_db: f32,
    #[serde(default = "default_forza_hud_layout")]
    pub forza_hud_layout: String,
    #[serde(default = "default_forza_hud_opacity")]
    pub forza_hud_opacity: f32,
    #[serde(default)]
    pub forza_hud_locked: bool,
    #[serde(default = "default_forza_hud_show_minimap")]
    pub forza_hud_show_minimap: bool,
    #[serde(default = "default_accent_color")]
    pub accent_color: String,
    /// Preserves unknown fields written by other GUI heads (Qt6 / Avalonia / future versions).
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            language: LanguagePref::Auto,
            channel_scroll: HashMap::new(),
            left_pane_width: DEFAULT_LEFT_PANE_WIDTH,
            left_channels_height: DEFAULT_LEFT_CHANNELS_HEIGHT,
            right_pane_width: DEFAULT_RIGHT_PANE_WIDTH,
            left_pane_collapsed: false,
            right_pane_collapsed: false,
            forza_chat_mirrored: false,
            forza_split_ratio: DEFAULT_FORZA_SPLIT_RATIO,
            voice_quality_preset: default_voice_preset(),
            voice_master_volume: DEFAULT_VOICE_MASTER_VOLUME,
            voice_vad_threshold_db: DEFAULT_VOICE_VAD_THRESHOLD_DB,
            forza_hud_layout: default_forza_hud_layout(),
            forza_hud_opacity: DEFAULT_FORZA_HUD_OPACITY,
            forza_hud_locked: false,
            forza_hud_show_minimap: true,
            accent_color: default_accent_color(),
            extra: HashMap::new(),
        }
    }
}

fn default_left_pane_width() -> f32 {
    DEFAULT_LEFT_PANE_WIDTH
}
fn default_left_channels_height() -> f32 {
    DEFAULT_LEFT_CHANNELS_HEIGHT
}
fn default_right_pane_width() -> f32 {
    DEFAULT_RIGHT_PANE_WIDTH
}
fn default_forza_split_ratio() -> f32 {
    DEFAULT_FORZA_SPLIT_RATIO
}
fn default_voice_preset() -> String {
    "voip_32k".to_string()
}
fn default_master_volume() -> f32 {
    DEFAULT_VOICE_MASTER_VOLUME
}
fn default_vad_threshold_db() -> f32 {
    DEFAULT_VOICE_VAD_THRESHOLD_DB
}
fn default_forza_hud_layout() -> String {
    "standard".to_string()
}
fn default_forza_hud_opacity() -> f32 {
    DEFAULT_FORZA_HUD_OPACITY
}
fn default_forza_hud_show_minimap() -> bool {
    true
}
fn default_accent_color() -> String {
    crate::theme::DEFAULT_ACCENT_HEX.to_string()
}

impl UiState {
    pub fn config_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("wireloom")
            .join("ui-state.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let mut st: Self = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        st.clamp_layout();
        st
    }

    pub fn save(&self) {
        let mut sanitized = self.clone();
        sanitized.clamp_layout();
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(&sanitized) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    /// Clamps persisted pane widths, split ratios, and numeric preferences to safe schema bounds.
    pub fn clamp_layout(&mut self) {
        self.left_pane_width = if self.left_pane_width.is_finite() {
            self.left_pane_width
                .clamp(MIN_LEFT_PANE_WIDTH, MAX_LEFT_PANE_WIDTH)
        } else {
            DEFAULT_LEFT_PANE_WIDTH
        };
        self.left_channels_height = if self.left_channels_height.is_finite() {
            self.left_channels_height
                .clamp(MIN_LEFT_CHANNELS_HEIGHT, MAX_LEFT_CHANNELS_HEIGHT)
        } else {
            DEFAULT_LEFT_CHANNELS_HEIGHT
        };
        self.right_pane_width = if self.right_pane_width.is_finite() {
            self.right_pane_width
                .clamp(MIN_RIGHT_PANE_WIDTH, MAX_RIGHT_PANE_WIDTH)
        } else {
            DEFAULT_RIGHT_PANE_WIDTH
        };
        self.forza_split_ratio = if self.forza_split_ratio.is_finite() {
            self.forza_split_ratio
                .clamp(MIN_FORZA_SPLIT_RATIO, MAX_FORZA_SPLIT_RATIO)
        } else {
            DEFAULT_FORZA_SPLIT_RATIO
        };
        self.voice_master_volume = if self.voice_master_volume.is_finite() {
            self.voice_master_volume.clamp(0.0, 2.0)
        } else {
            DEFAULT_VOICE_MASTER_VOLUME
        };
        self.voice_vad_threshold_db = if self.voice_vad_threshold_db.is_finite() {
            self.voice_vad_threshold_db.clamp(-80.0, -10.0)
        } else {
            DEFAULT_VOICE_VAD_THRESHOLD_DB
        };
        self.forza_hud_opacity = if self.forza_hud_opacity.is_finite() {
            self.forza_hud_opacity.clamp(0.25, 1.0)
        } else {
            DEFAULT_FORZA_HUD_OPACITY
        };
        if !matches!(
            self.forza_hud_layout.as_str(),
            "standard" | "compact" | "dual"
        ) {
            self.forza_hud_layout = default_forza_hud_layout();
        }
        if self.voice_quality_preset.trim().is_empty() {
            self.voice_quality_preset = default_voice_preset();
        }
        self.accent_color = crate::theme::normalize_accent_hex(&self.accent_color);
    }

    /// Resets sidebar widths, collapse states, and Forza split ratio to schema defaults.
    pub fn reset_layout(&mut self) {
        self.left_pane_width = DEFAULT_LEFT_PANE_WIDTH;
        self.left_channels_height = DEFAULT_LEFT_CHANNELS_HEIGHT;
        self.right_pane_width = DEFAULT_RIGHT_PANE_WIDTH;
        self.left_pane_collapsed = false;
        self.right_pane_collapsed = false;
        self.forza_split_ratio = DEFAULT_FORZA_SPLIT_RATIO;
        self.forza_chat_mirrored = false;
    }

    pub fn get_scroll(&self, channel_id: &str) -> Option<&ChannelScrollState> {
        self.channel_scroll.get(channel_id)
    }

    pub fn set_scroll(&mut self, channel_id: &str, state: ChannelScrollState) -> bool {
        if self.channel_scroll.get(channel_id) == Some(&state) {
            return false;
        }
        self.channel_scroll.insert(channel_id.to_string(), state);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_matches_schema_contract() {
        let st = UiState::default();
        assert_eq!(st.left_pane_width, 250.0);
        assert_eq!(st.left_channels_height, 150.0);
        assert_eq!(st.right_pane_width, 330.0);
        assert!(!st.left_pane_collapsed);
        assert!(!st.right_pane_collapsed);
        assert!((st.forza_split_ratio - 0.66).abs() < 1e-6);
        assert!(!st.forza_chat_mirrored);
        assert!((st.voice_master_volume - 1.0).abs() < 1e-6);
        assert!((st.voice_vad_threshold_db - (-45.0)).abs() < 1e-6);
        assert_eq!(st.voice_quality_preset, "voip_32k");
    }

    #[test]
    fn clamp_layout_sanitizes_extreme_and_nan_values() {
        let mut st = UiState {
            left_pane_width: 9999.0,
            left_channels_height: -10.0,
            right_pane_width: f32::NAN,
            forza_split_ratio: 0.05,
            voice_master_volume: 5.0,
            voice_vad_threshold_db: 12.0,
            forza_hud_opacity: 0.0,
            forza_hud_layout: "bogus".to_string(),
            ..UiState::default()
        };
        st.clamp_layout();
        assert_eq!(st.left_pane_width, MAX_LEFT_PANE_WIDTH);
        assert_eq!(st.left_channels_height, MIN_LEFT_CHANNELS_HEIGHT);
        assert_eq!(st.right_pane_width, DEFAULT_RIGHT_PANE_WIDTH);
        assert_eq!(st.forza_split_ratio, MIN_FORZA_SPLIT_RATIO);
        assert_eq!(st.voice_master_volume, 2.0);
        assert_eq!(st.voice_vad_threshold_db, -10.0);
        assert_eq!(st.forza_hud_opacity, 0.25);
        assert_eq!(st.forza_hud_layout, "standard");
    }

    #[test]
    fn preserves_unknown_fields_and_deserializes_legacy_json() {
        let legacy = r#"{
            "language": "zh-Hans",
            "channel_scroll": {
                "general": { "at_bottom": true, "fraction": 1.0 }
            },
            "future_client_flag": 42
        }"#;
        let mut st: UiState = serde_json::from_str(legacy).expect("parse legacy json");
        st.clamp_layout();
        assert_eq!(st.language, LanguagePref::ZhHans);
        assert_eq!(st.left_pane_width, 250.0);
        assert_eq!(st.right_pane_width, 330.0);
        assert_eq!(st.extra.get("future_client_flag"), Some(&Value::from(42)));

        let out = serde_json::to_string(&st).expect("serialize");
        let reparsed: Value = serde_json::from_str(&out).expect("reparse");
        assert_eq!(reparsed["future_client_flag"], Value::from(42));
        assert_eq!(reparsed["left_pane_width"], Value::from(250.0));
    }
}
