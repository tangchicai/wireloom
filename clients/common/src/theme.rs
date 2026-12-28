//! Unified theme accent tokens shared across all 5 GUI heads.

pub const DEFAULT_ACCENT_HEX: &str = "#2563EB";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentPreset {
    pub name_en: &'static str,
    pub name_zh: &'static str,
    pub hex: &'static str,
}

pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset { name_en: "Ocean Blue", name_zh: "海洋蓝", hex: "#2563EB" },
    AccentPreset { name_en: "Sky Cyan",   name_zh: "天青蓝", hex: "#0EA5E9" },
    AccentPreset { name_en: "Emerald",    name_zh: "翡翠绿", hex: "#10B981" },
    AccentPreset { name_en: "Violet",     name_zh: "极光紫", hex: "#8B5CF6" },
    AccentPreset { name_en: "Rose",       name_zh: "绯红粉", hex: "#F43F5E" },
    AccentPreset { name_en: "Amber",      name_zh: "琥珀橙", hex: "#F59E0B" },
];

/// Normalizes a user-provided hex string (`"#2563eb"` or `"2563EB"`) to uppercase `"#RRGGBB"`.
/// Returns `DEFAULT_ACCENT_HEX` on invalid input.
pub fn normalize_accent_hex(input: &str) -> String {
    let raw = input.trim().trim_start_matches('#');
    if raw.len() == 6 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{}", raw.to_ascii_uppercase())
    } else {
        DEFAULT_ACCENT_HEX.to_string()
    }
}

/// Parses `"#RRGGBB"` into `(r, g, b)` bytes.
pub fn parse_hex_rgb(input: &str) -> (u8, u8, u8) {
    let norm = normalize_accent_hex(input);
    let hex = &norm[1..];
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(0x25);
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(0x63);
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(0xEB);
    (r, g, b)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeTokens {
    pub accent_rgb: u32,
    pub accent_hover_rgb: u32,
    pub accent_soft_bg_rgb: u32,
    pub accent_border_rgb: u32,
    pub accent_text_rgb: u32,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

fn mix_u8(a: u8, b: u8, t: f32) -> u8 {
    ((a as f32) * (1.0 - t) + (b as f32) * t).round().clamp(0.0, 255.0) as u8
}

fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

impl ThemeTokens {
    pub fn from_hex(hex: &str) -> Self {
        let (r, g, b) = parse_hex_rgb(hex);
        // Hover: slightly brighter (+14% toward white)
        let hr = mix_u8(r, 255, 0.14);
        let hg = mix_u8(g, 255, 0.14);
        let hb = mix_u8(b, 255, 0.14);
        // Soft surface bg: 18% accent blended over dark canvas #0f1624
        let sr = mix_u8(0x0f, r, 0.22);
        let sg = mix_u8(0x16, g, 0.22);
        let sb = mix_u8(0x24, b, 0.22);
        // Border: 55% accent over #1e293b
        let br = mix_u8(0x1e, r, 0.58);
        let bg = mix_u8(0x29, g, 0.58);
        let bb = mix_u8(0x3b, b, 0.58);
        // Light accent text (readable on dark surfaces): 45% toward white
        let tr = mix_u8(r, 255, 0.42);
        let tg = mix_u8(g, 255, 0.42);
        let tb = mix_u8(b, 255, 0.42);
        Self {
            accent_rgb: pack_rgb(r, g, b),
            accent_hover_rgb: pack_rgb(hr, hg, hb),
            accent_soft_bg_rgb: pack_rgb(sr, sg, sb),
            accent_border_rgb: pack_rgb(br, bg, bb),
            accent_text_rgb: pack_rgb(tr, tg, tb),
            r,
            g,
            b,
        }
    }

    pub fn accent_css_hex(&self) -> String {
        format!("#{:06X}", self.accent_rgb)
    }

    pub fn hover_css_hex(&self) -> String {
        format!("#{:06X}", self.accent_hover_rgb)
    }

    pub fn soft_bg_css_hex(&self) -> String {
        format!("#{:06X}", self.accent_soft_bg_rgb)
    }

    pub fn border_css_hex(&self) -> String {
        format!("#{:06X}", self.accent_border_rgb)
    }

    pub fn text_css_hex(&self) -> String {
        format!("#{:06X}", self.accent_text_rgb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_derives_theme_tokens() {
        assert_eq!(normalize_accent_hex("0ea5e9"), "#0EA5E9");
        assert_eq!(normalize_accent_hex("#10b981"), "#10B981");
        assert_eq!(normalize_accent_hex("invalid"), DEFAULT_ACCENT_HEX);
        let t = ThemeTokens::from_hex("#10B981");
        assert_eq!(t.accent_rgb, 0x10B981);
        assert_eq!(t.accent_css_hex(), "#10B981");
    }
}
