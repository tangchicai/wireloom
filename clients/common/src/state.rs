use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::i18n::LanguagePref;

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
/// (language switch, channel switch after scrolling, or clean exit) — NEVER on idle timers.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UiState {
    #[serde(default)]
    pub language: LanguagePref,
    #[serde(default)]
    pub channel_scroll: HashMap<String, ChannelScrollState>,
    #[serde(default)]
    pub forza_chat_mirrored: bool,
    #[serde(default = "default_forza_split_ratio")]
    pub forza_split_ratio: f32,
    #[serde(default = "default_voice_preset")]
    pub voice_quality_preset: String,
    #[serde(default = "default_master_volume")]
    pub voice_master_volume: f32,
}

fn default_forza_split_ratio() -> f32 {
    0.66
}
fn default_voice_preset() -> String {
    "voip_32k".to_string()
}
fn default_master_volume() -> f32 {
    1.0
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
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(self) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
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
