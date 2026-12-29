//! Unified Pure Neutral Obsidian + Dynamic Tiered Accent Token Engine
//! shared across all 5 GUI heads (Iced, GPUI, GTK4, Qt6, Avalonia 12).

pub const DEFAULT_ACCENT_HEX: &str = "#52525B"; // Graphite (Pure Neutral Obsidian, 0% tint)

// Base Pure Neutral Obsidian layers (zero blue cast)
pub const OBSIDIAN_L0: u32 = 0x0D0D0F; // Nav rail + Top bar + Bottom bar
pub const OBSIDIAN_L1: u32 = 0x121215; // Sidebar (Channels + Peers)
pub const OBSIDIAN_L2: u32 = 0x17171B; // Main canvas (Chat / Files / Settings)
pub const OBSIDIAN_L3: u32 = 0x1E1E24; // Elevated surfaces (bubbles, cards, inputs, popups, menus)
pub const OBSIDIAN_L3_HOVER: u32 = 0x25252D;
pub const OBSIDIAN_BADGE_BG: u32 = 0x26262E;
pub const OBSIDIAN_BADGE_TEXT: u32 = 0xC8CBD3;
pub const OBSIDIAN_TEXT_PRIMARY: u32 = 0xECEEF2;
pub const OBSIDIAN_TEXT_SECONDARY: u32 = 0x8E929B;
pub const OBSIDIAN_TEXT_MUTED: u32 = 0x5C606A;
pub const OBSIDIAN_BORDER_REST_OPAQUE: u32 = 0x2A2A32;
pub const OBSIDIAN_BORDER_HIGHLIGHT_OPAQUE: u32 = 0x3A3A44;

// Locked Semantic Colors (NEVER overridden by custom accent color)
pub const SEMANTIC_CONNECTED: u32 = 0x22C55E; // Emerald green
pub const SEMANTIC_DISCONNECTED: u32 = 0xEF4444; // Alert red
pub const SEMANTIC_WARNING: u32 = 0xF59E0B; // Amber yellow
pub const SEMANTIC_DANGER: u32 = 0xDC2626; // Destructive confirm red
pub const SEMANTIC_DANGER_HOVER: u32 = 0xEF4444; // Close / Danger hover red

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentPreset {
    pub name_en: &'static str,
    pub name_zh: &'static str,
    pub hex: &'static str,
}

pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset { name_en: "Graphite", name_zh: "黑灰极简", hex: "#52525B" },
    AccentPreset { name_en: "Indigo",   name_zh: "电光靛",   hex: "#4F46E5" },
    AccentPreset { name_en: "Crimson",  name_zh: "绯红",     hex: "#DC2626" },
    AccentPreset { name_en: "Emerald",  name_zh: "翡翠绿",   hex: "#059669" },
    AccentPreset { name_en: "Violet",   name_zh: "丁香紫",   hex: "#7C3AED" },
    AccentPreset { name_en: "Amber",    name_zh: "琥珀金",   hex: "#D97706" },
    AccentPreset { name_en: "Cyan",     name_zh: "深海青",   hex: "#0891B2" },
    AccentPreset { name_en: "Rose",     name_zh: "玫瑰红",   hex: "#E11D48" },
];

/// Normalizes a user-provided hex string (`"#4f46e5"` or `"4F46E5"`) to uppercase `"#RRGGBB"`.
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
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(0x52);
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(0x52);
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(0x5B);
    (r, g, b)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeTokens {
    pub is_graphite: bool,
    // Primary Accent (WCAG >= 4.5:1 for white text)
    pub accent_rgb: u32,
    pub accent_hover_rgb: u32,
    pub accent_soft_bg_rgb: u32,
    pub accent_border_rgb: u32,
    pub accent_text_rgb: u32,
    pub focus_border_rgb: u32,
    // Tiered Obsidian Surface Hierarchy (zero blue cast; 0% tint in Graphite, soft tiered tint otherwise)
    pub bg_l0_rgb: u32,       // Nav rail + Top bar + Bottom bar (~6.5% tint)
    pub bg_l1_rgb: u32,       // Sidebar Channels + Peers (~7.5% tint)
    pub bg_l2_rgb: u32,       // Main Chat / Files / Settings canvas (~2.5% tint)
    pub bg_l3_rgb: u32,       // Bubbles, Peer cards, Inputs, Popups, Menus (~3.5% tint)
    pub bg_l3_hover_rgb: u32, // Hover surface (~5.5% tint)
    pub badge_bg_rgb: u32,    // Neutral dark badge / secondary button bg
    pub badge_text_rgb: u32,  // Neutral badge / secondary button text
    pub border_rgb: u32,      // Low-noise subtle divider/border
    pub border_hi_rgb: u32,   // Hover / subtle highlighted border
    pub text_primary_rgb: u32,
    pub text_secondary_rgb: u32,
    pub text_muted_rgb: u32,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

fn srgb_to_linear(c: u8) -> f32 {
    let v = (c as f32) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> u8 {
    let clamped = v.clamp(0.0, 1.0);
    let s = if clamped <= 0.0031308 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn unpack_rgb(rgb: u32) -> (u8, u8, u8) {
    (((rgb >> 16) & 0xFF) as u8, ((rgb >> 8) & 0xFF) as u8, (rgb & 0xFF) as u8)
}

fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Gamma-correct linear-RGB mix (avoids muddy sRGB interpolation and matches CSS OKLCH/linear perception).
pub fn mix_linear_rgb(base: u32, tint: u32, t: f32) -> u32 {
    let (br, bg, bb) = unpack_rgb(base);
    let (tr, tg, tb) = unpack_rgb(tint);
    let k = t.clamp(0.0, 1.0);
    let r = linear_to_srgb(srgb_to_linear(br) * (1.0 - k) + srgb_to_linear(tr) * k);
    let g = linear_to_srgb(srgb_to_linear(bg) * (1.0 - k) + srgb_to_linear(tg) * k);
    let b = linear_to_srgb(srgb_to_linear(bb) * (1.0 - k) + srgb_to_linear(tb) * k);
    pack_rgb(r, g, b)
}

/// Calibrates an accent color so pure `#FFFFFF` text on top achieves WCAG >= 4.5:1 contrast.
/// (For `#FFFFFF`, relative luminance L1 = 1.0, so (1.0 + 0.05) / (L2 + 0.05) >= 4.5 => L2 <= 0.1833.)
fn calibrate_accent_for_white_text(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let rl = srgb_to_linear(r);
    let gl = srgb_to_linear(g);
    let bl = srgb_to_linear(b);
    let lum = 0.2126 * rl + 0.7152 * gl + 0.0722 * bl;
    const MAX_LUM: f32 = 0.182;
    if lum <= MAX_LUM {
        return (r, g, b);
    }
    let scale = (MAX_LUM / lum).clamp(0.15, 1.0);
    (
        linear_to_srgb(rl * scale),
        linear_to_srgb(gl * scale),
        linear_to_srgb(bl * scale),
    )
}

fn is_achromatic_gray(r: u8, g: u8, b: u8) -> bool {
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    (max_c - min_c) <= 18
}

impl ThemeTokens {
    pub fn from_hex(hex: &str) -> Self {
        let (raw_r, raw_g, raw_b) = parse_hex_rgb(hex);
        let is_graphite = is_achromatic_gray(raw_r, raw_g, raw_b);

        if is_graphite {
            // Pure Neutral Obsidian — 0% chromatic tint across every layer
            let (ar, ag, ab) = calibrate_accent_for_white_text(raw_r.max(0x4A), raw_g.max(0x4A), raw_b.max(0x52));
            let accent = pack_rgb(ar, ag, ab);
            let hover = mix_linear_rgb(accent, 0xFFFFFF, 0.10);
            return Self {
                is_graphite: true,
                accent_rgb: accent,
                accent_hover_rgb: hover,
                accent_soft_bg_rgb: 0x24242B,
                accent_border_rgb: 0x454550,
                accent_text_rgb: 0xD4D7DF,
                focus_border_rgb: 0x6A6E7A, // Crisp subtle neutral white-gray glow
                bg_l0_rgb: OBSIDIAN_L0,
                bg_l1_rgb: OBSIDIAN_L1,
                bg_l2_rgb: OBSIDIAN_L2,
                bg_l3_rgb: OBSIDIAN_L3,
                bg_l3_hover_rgb: OBSIDIAN_L3_HOVER,
                badge_bg_rgb: OBSIDIAN_BADGE_BG,
                badge_text_rgb: OBSIDIAN_BADGE_TEXT,
                border_rgb: OBSIDIAN_BORDER_REST_OPAQUE,
                border_hi_rgb: OBSIDIAN_BORDER_HIGHLIGHT_OPAQUE,
                text_primary_rgb: OBSIDIAN_TEXT_PRIMARY,
                text_secondary_rgb: OBSIDIAN_TEXT_SECONDARY,
                text_muted_rgb: OBSIDIAN_TEXT_MUTED,
                r: ar,
                g: ag,
                b: ab,
            };
        }

        let (ar, ag, ab) = calibrate_accent_for_white_text(raw_r, raw_g, raw_b);
        let accent = pack_rgb(ar, ag, ab);
        let raw_packed = pack_rgb(raw_r, raw_g, raw_b);
        let hover = mix_linear_rgb(accent, 0xFFFFFF, 0.12);

        // Soft tiered mixing:
        // - Left nav & sidebar (L0/L1): 6.5% / 7.5% tint for restrained thematic atmosphere
        // - Main chat canvas (L2): 2.5% ultra-subtle tint for maximum readability
        // - Elevated surfaces / bubbles / inputs / popups (L3): 3.5% tint (unified temperature!)
        let bg_l0 = mix_linear_rgb(OBSIDIAN_L0, raw_packed, 0.065);
        let bg_l1 = mix_linear_rgb(OBSIDIAN_L1, raw_packed, 0.075);
        let bg_l2 = mix_linear_rgb(OBSIDIAN_L2, raw_packed, 0.025);
        let bg_l3 = mix_linear_rgb(OBSIDIAN_L3, raw_packed, 0.035);
        let bg_l3_hover = mix_linear_rgb(OBSIDIAN_L3_HOVER, raw_packed, 0.055);
        let badge_bg = mix_linear_rgb(OBSIDIAN_BADGE_BG, raw_packed, 0.02);
        let border_rest = mix_linear_rgb(OBSIDIAN_BORDER_REST_OPAQUE, raw_packed, 0.06);
        let border_hi = mix_linear_rgb(OBSIDIAN_BORDER_HIGHLIGHT_OPAQUE, raw_packed, 0.12);
        let soft_bg = mix_linear_rgb(bg_l1, raw_packed, 0.16);
        let accent_border = mix_linear_rgb(bg_l3, raw_packed, 0.42);
        let focus_border = mix_linear_rgb(bg_l3, raw_packed, 0.48);
        let accent_text = mix_linear_rgb(raw_packed, 0xFFFFFF, 0.42);

        Self {
            is_graphite: false,
            accent_rgb: accent,
            accent_hover_rgb: hover,
            accent_soft_bg_rgb: soft_bg,
            accent_border_rgb: accent_border,
            accent_text_rgb: accent_text,
            focus_border_rgb: focus_border,
            bg_l0_rgb: bg_l0,
            bg_l1_rgb: bg_l1,
            bg_l2_rgb: bg_l2,
            bg_l3_rgb: bg_l3,
            bg_l3_hover_rgb: bg_l3_hover,
            badge_bg_rgb: badge_bg,
            badge_text_rgb: OBSIDIAN_BADGE_TEXT,
            border_rgb: border_rest,
            border_hi_rgb: border_hi,
            text_primary_rgb: OBSIDIAN_TEXT_PRIMARY,
            text_secondary_rgb: OBSIDIAN_TEXT_SECONDARY,
            text_muted_rgb: OBSIDIAN_TEXT_MUTED,
            r: ar,
            g: ag,
            b: ab,
        }
    }

    pub fn css_hex(rgb: u32) -> String {
        format!("#{:06X}", rgb & 0x00FF_FFFF)
    }

    pub fn accent_css_hex(&self) -> String {
        Self::css_hex(self.accent_rgb)
    }

    pub fn hover_css_hex(&self) -> String {
        Self::css_hex(self.accent_hover_rgb)
    }

    pub fn soft_bg_css_hex(&self) -> String {
        Self::css_hex(self.accent_soft_bg_rgb)
    }

    pub fn border_css_hex(&self) -> String {
        Self::css_hex(self.accent_border_rgb)
    }

    pub fn focus_border_css_hex(&self) -> String {
        Self::css_hex(self.focus_border_rgb)
    }

    pub fn text_css_hex(&self) -> String {
        Self::css_hex(self.accent_text_rgb)
    }

    pub fn l0_css_hex(&self) -> String {
        Self::css_hex(self.bg_l0_rgb)
    }

    pub fn l1_css_hex(&self) -> String {
        Self::css_hex(self.bg_l1_rgb)
    }

    pub fn l2_css_hex(&self) -> String {
        Self::css_hex(self.bg_l2_rgb)
    }

    pub fn l3_css_hex(&self) -> String {
        Self::css_hex(self.bg_l3_rgb)
    }

    pub fn l3_hover_css_hex(&self) -> String {
        Self::css_hex(self.bg_l3_hover_rgb)
    }

    pub fn badge_bg_css_hex(&self) -> String {
        Self::css_hex(self.badge_bg_rgb)
    }

    pub fn subtle_border_css_hex(&self) -> String {
        Self::css_hex(self.border_rgb)
    }

    pub fn highlight_border_css_hex(&self) -> String {
        Self::css_hex(self.border_hi_rgb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obsidian_graphite_has_zero_chromatic_tint() {
        let g = ThemeTokens::from_hex(DEFAULT_ACCENT_HEX);
        assert!(g.is_graphite);
        assert_eq!(g.bg_l0_rgb, OBSIDIAN_L0);
        assert_eq!(g.bg_l1_rgb, OBSIDIAN_L1);
        assert_eq!(g.bg_l2_rgb, OBSIDIAN_L2);
        assert_eq!(g.bg_l3_rgb, OBSIDIAN_L3);
    }

    #[test]
    fn chromatic_accent_calibrates_wcag_and_tiers_surfaces() {
        // Bright yellow/cyan must be calibrated downward so white text stays >= 4.5:1
        let t = ThemeTokens::from_hex("#FACC15");
        assert!(!t.is_graphite);
        let lum = 0.2126 * srgb_to_linear(t.r)
            + 0.7152 * srgb_to_linear(t.g)
            + 0.0722 * srgb_to_linear(t.b);
        let contrast = (1.0 + 0.05) / (lum + 0.05);
        assert!(contrast >= 4.45, "expected >=4.5:1 white contrast, got {contrast}");
        // Sidebar (L1) should be noticeably more tinted than main canvas (L2)
        assert_ne!(t.bg_l1_rgb, OBSIDIAN_L1);
        assert_ne!(t.bg_l2_rgb, OBSIDIAN_L2);
    }
}
