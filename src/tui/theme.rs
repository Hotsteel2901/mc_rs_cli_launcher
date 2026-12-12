//! Dynamic themes, palettes, gradient text, and formatting helpers for the TUI.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use crate::tui::i18n::Lang;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeId {
    #[default]
    Emerald = 0,
    Catppuccin = 1,
    TokyoNight = 2,
    Nord = 3,
    Classic = 4,
}

impl ThemeId {
    pub const ALL: [ThemeId; 5] = [
        ThemeId::Emerald,
        ThemeId::Catppuccin,
        ThemeId::TokyoNight,
        ThemeId::Nord,
        ThemeId::Classic,
    ];

    pub fn from_code(code: &str) -> Self {
        match code.trim().to_ascii_lowercase().as_str() {
            "catppuccin" | "mocha" => Self::Catppuccin,
            "tokyo" | "tokyonight" | "tokyo-night" | "tokyo_night" => Self::TokyoNight,
            "nord" => Self::Nord,
            "classic" | "legacy" => Self::Classic,
            _ => Self::Emerald,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Emerald => "emerald",
            Self::Catppuccin => "catppuccin",
            Self::TokyoNight => "tokyo",
            Self::Nord => "nord",
            Self::Classic => "classic",
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Emerald => lang.pick("Emerald", "翡翠深灰"),
            Self::Catppuccin => "Catppuccin",
            Self::TokyoNight => "Tokyo Night",
            Self::Nord => lang.pick("Nord", "北欧冰蓝"),
            Self::Classic => lang.pick("Classic", "经典暗色"),
        }
    }

    pub fn next(self) -> Self {
        let index = Self::ALL.iter().position(|item| *item == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let index = Self::ALL.iter().position(|item| *item == self).unwrap_or(0);
        Self::ALL[(index + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Catppuccin,
            2 => Self::TokyoNight,
            3 => Self::Nord,
            4 => Self::Classic,
            _ => Self::Emerald,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color,
    pub surface: Color,
    pub surface_alt: Color,
    pub surface_hi: Color,
    pub border: Color,
    pub border_hi: Color,
    pub text: Color,
    pub text_dim: Color,
    pub text_faint: Color,
    pub green: Color,
    pub lime: Color,
    pub cyan: Color,
    pub blue: Color,
    pub gold: Color,
    pub red: Color,
    pub purple: Color,
    pub pink: Color,
    pub orange: Color,
}

const EMERALD_PALETTE: Palette = Palette {
    bg: Color::Rgb(11, 15, 23),
    surface: Color::Rgb(18, 24, 36),
    surface_alt: Color::Rgb(26, 34, 49),
    surface_hi: Color::Rgb(34, 45, 65),
    border: Color::Rgb(46, 58, 80),
    border_hi: Color::Rgb(84, 106, 144),
    text: Color::Rgb(232, 238, 247),
    text_dim: Color::Rgb(142, 156, 180),
    text_faint: Color::Rgb(126, 142, 168),
    green: Color::Rgb(74, 222, 128),
    lime: Color::Rgb(163, 240, 128),
    cyan: Color::Rgb(56, 189, 248),
    blue: Color::Rgb(110, 162, 248),
    gold: Color::Rgb(251, 191, 36),
    red: Color::Rgb(248, 113, 113),
    purple: Color::Rgb(167, 139, 250),
    pink: Color::Rgb(244, 143, 177),
    orange: Color::Rgb(251, 146, 60),
};

const CATPPUCCIN_PALETTE: Palette = Palette {
    bg: Color::Rgb(24, 24, 37),          // Mantle
    surface: Color::Rgb(30, 30, 46),     // Base
    surface_alt: Color::Rgb(42, 43, 60), // Surface0 tinted
    surface_hi: Color::Rgb(56, 58, 80),
    border: Color::Rgb(69, 71, 90), // Surface1
    border_hi: Color::Rgb(108, 112, 134),
    text: Color::Rgb(205, 214, 244), // Text
    text_dim: Color::Rgb(166, 173, 200),
    text_faint: Color::Rgb(146, 150, 177),
    green: Color::Rgb(166, 227, 161),  // Green
    lime: Color::Rgb(148, 226, 213),   // Teal
    cyan: Color::Rgb(137, 220, 235),   // Sky
    blue: Color::Rgb(137, 180, 250),   // Blue
    gold: Color::Rgb(249, 226, 175),   // Yellow
    red: Color::Rgb(243, 139, 168),    // Red
    purple: Color::Rgb(203, 166, 247), // Mauve
    pink: Color::Rgb(245, 194, 231),   // Pink
    orange: Color::Rgb(250, 179, 135), // Peach
};

const TOKYO_PALETTE: Palette = Palette {
    bg: Color::Rgb(22, 22, 30),
    surface: Color::Rgb(26, 27, 38),
    surface_alt: Color::Rgb(36, 40, 59),
    surface_hi: Color::Rgb(49, 55, 82),
    border: Color::Rgb(65, 72, 104),
    border_hi: Color::Rgb(105, 118, 166),
    text: Color::Rgb(192, 202, 245),
    text_dim: Color::Rgb(144, 156, 202),
    text_faint: Color::Rgb(139, 150, 191),
    green: Color::Rgb(158, 206, 106),
    lime: Color::Rgb(115, 218, 202),
    cyan: Color::Rgb(125, 207, 255),
    blue: Color::Rgb(122, 162, 247),
    gold: Color::Rgb(224, 175, 104),
    red: Color::Rgb(247, 118, 142),
    purple: Color::Rgb(187, 154, 247),
    pink: Color::Rgb(255, 117, 160),
    orange: Color::Rgb(255, 158, 100),
};

const NORD_PALETTE: Palette = Palette {
    bg: Color::Rgb(36, 41, 51),
    surface: Color::Rgb(46, 52, 64),
    surface_alt: Color::Rgb(59, 66, 82),
    surface_hi: Color::Rgb(67, 76, 94),
    border: Color::Rgb(76, 86, 106),
    border_hi: Color::Rgb(118, 132, 158),
    text: Color::Rgb(236, 239, 244),
    text_dim: Color::Rgb(206, 214, 226),
    text_faint: Color::Rgb(168, 181, 205),
    green: Color::Rgb(163, 190, 140),
    lime: Color::Rgb(143, 188, 187),
    cyan: Color::Rgb(136, 192, 208),
    blue: Color::Rgb(129, 161, 193),
    gold: Color::Rgb(235, 203, 139),
    red: Color::Rgb(191, 97, 106),
    purple: Color::Rgb(180, 142, 173),
    pink: Color::Rgb(210, 150, 180),
    orange: Color::Rgb(208, 135, 112),
};

const CLASSIC_PALETTE: Palette = Palette {
    bg: Color::Rgb(9, 12, 18),
    surface: Color::Rgb(18, 23, 33),
    surface_alt: Color::Rgb(25, 31, 44),
    surface_hi: Color::Rgb(36, 44, 62),
    border: Color::Rgb(46, 58, 78),
    border_hi: Color::Rgb(82, 102, 136),
    text: Color::Rgb(229, 235, 245),
    text_dim: Color::Rgb(135, 149, 173),
    text_faint: Color::Rgb(125, 140, 164),
    green: Color::Rgb(122, 214, 100),
    lime: Color::Rgb(190, 246, 128),
    cyan: Color::Rgb(92, 205, 235),
    blue: Color::Rgb(122, 160, 245),
    gold: Color::Rgb(245, 199, 91),
    red: Color::Rgb(240, 110, 120),
    purple: Color::Rgb(176, 145, 245),
    pink: Color::Rgb(240, 150, 195),
    orange: Color::Rgb(245, 156, 92),
};

/// Keep the layout and semantic focus markers identical on restricted terminals.
/// Map the completed frame, including mixed shades used by overlays and badges.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TerminalColors {
    Rgb,
    Indexed,
    Mono,
}

impl TerminalColors {
    pub fn detect() -> Self {
        let term = std::env::var("TERM").unwrap_or_default();
        let color = std::env::var("COLORTERM").unwrap_or_default();
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        Self::resolve(
            &term,
            &color,
            no_color,
            std::env::var_os("WT_SESSION").is_some(),
        )
    }

    fn resolve(term: &str, color: &str, no_color: bool, windows_terminal: bool) -> Self {
        let term = term.to_ascii_lowercase();
        if no_color || term.ends_with("-mono") {
            Self::Mono
        } else if matches!(color.to_ascii_lowercase().as_str(), "truecolor" | "24bit")
            || term.contains("direct")
            || windows_terminal
        {
            Self::Rgb
        } else if term.contains("256color") {
            Self::Indexed
        } else {
            // No reliable ANSI palette: use terminal defaults and text/weight/underline.
            Self::Mono
        }
    }

    fn indexed(c: Color) -> Color {
        let Color::Rgb(r, g, b) = c else {
            return c;
        };
        let cube = |v: u8| {
            if v < 48 {
                0
            } else if v < 115 {
                1
            } else {
                2 + (v - 115) / 40
            }
        };
        let rgb = [r, g, b];
        let steps = rgb.map(cube);
        let mean = (r as i32 + g as i32 + b as i32) / 3;
        let grey = ((mean - 3) / 10).clamp(0, 23);
        let distance = |other: [i32; 3]| {
            rgb.iter()
                .zip(other)
                .map(|(&v, t)| (v as i32 - t).pow(2))
                .sum::<i32>()
        };
        if distance([grey * 10 + 8; 3])
            < distance(steps.map(|s| if s == 0 { 0 } else { 55 + 40 * s as i32 }))
        {
            Color::Indexed(232 + grey as u8)
        } else {
            Color::Indexed(16 + steps[0] * 36 + steps[1] * 6 + steps[2])
        }
    }

    pub fn apply(self, buf: &mut ratatui::buffer::Buffer) {
        if self == Self::Rgb {
            return;
        }
        for cell in &mut buf.content {
            if self == Self::Mono {
                cell.fg = Color::Reset;
                cell.bg = Color::Reset;
            } else {
                cell.fg = Self::indexed(cell.fg);
                cell.bg = Self::indexed(cell.bg);
                if cell.fg == cell.bg && cell.bg != Color::Reset && !cell.symbol().trim().is_empty()
                {
                    cell.fg = if matches!(cell.bg, Color::Indexed(231 | 247..=255)) {
                        Color::Indexed(16)
                    } else {
                        Color::Indexed(255)
                    };
                }
            }
        }
    }
}

static ACTIVE_THEME: AtomicU8 = AtomicU8::new(0);

pub fn set_theme(id: ThemeId) {
    ACTIVE_THEME.store(id as u8, Ordering::Relaxed);
}

pub fn current_theme() -> ThemeId {
    ThemeId::from_u8(ACTIVE_THEME.load(Ordering::Relaxed))
}

pub fn palette_for(id: ThemeId) -> &'static Palette {
    match id {
        ThemeId::Emerald => &EMERALD_PALETTE,
        ThemeId::Catppuccin => &CATPPUCCIN_PALETTE,
        ThemeId::TokyoNight => &TOKYO_PALETTE,
        ThemeId::Nord => &NORD_PALETTE,
        ThemeId::Classic => &CLASSIC_PALETTE,
    }
}

pub fn palette() -> &'static Palette {
    palette_for(current_theme())
}

pub const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn spinner(frame: u64) -> &'static str {
    SPINNER[(frame as usize / 2) % SPINNER.len()]
}

/// 0..1 smooth sine ease used for subtle status indicators.
pub fn pulse(t: f64, speed: f64) -> f64 {
    ((t * speed).sin() * 0.5 + 0.5).clamp(0.0, 1.0)
}

pub fn ease_out_back(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

pub fn lerp_u8(a: u8, b: u8, t: f64) -> u8 {
    let t = t.clamp(0.0, 1.0);
    (a as f64 + (b as f64 - a as f64) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

pub fn mix(a: Color, b: Color, t: f64) -> Color {
    match (a, b) {
        (Color::Rgb(ar, ag, ab), Color::Rgb(br, bg, bb)) => {
            Color::Rgb(lerp_u8(ar, br, t), lerp_u8(ag, bg, t), lerp_u8(ab, bb, t))
        }
        _ => b,
    }
}

pub fn brighten(color: Color, amount: f64) -> Color {
    mix(color, Color::Rgb(255, 255, 255), amount.clamp(0.0, 1.0))
}

/// A per-character gradient with a soft travelling shimmer.
pub fn gradient_text_bg(
    value: &str,
    from: Color,
    to: Color,
    bg: Color,
    phase: f64,
    bold: bool,
) -> Vec<Span<'static>> {
    let count = value.chars().count().max(1);
    value
        .chars()
        .enumerate()
        .map(|(i, ch)| {
            let t = i as f64 / count.saturating_sub(1).max(1) as f64;
            let mut color = mix(from, to, t);
            let shimmer = ((i as f64 * 0.55) - phase * 1.6).sin() * 0.5 + 0.5;
            color = brighten(color, shimmer.powf(8.0) * 0.2);
            let mut style = Style::default().fg(color).bg(bg);
            if bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            Span::styled(ch.to_string(), style)
        })
        .collect()
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn format_speed(bps: f64) -> String {
    if !bps.is_finite() || bps <= 0.0 {
        return "0 B/s".into();
    }
    format!("{}/s", format_bytes(bps as u64))
}

pub fn format_eta(remaining_bytes: u64, bps: f64) -> String {
    if remaining_bytes == 0 {
        return "0s".into();
    }
    if !bps.is_finite() || bps < 256.0 {
        return "—".into();
    }
    let secs = (remaining_bytes as f64 / bps).ceil() as u64;
    if secs >= 3600 {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

pub fn format_playtime(secs: u64, chinese: bool) -> String {
    if secs == 0 {
        return if chinese {
            "未游玩".into()
        } else {
            "never".into()
        };
    }
    if secs < 60 {
        return if chinese {
            "<1 分钟".into()
        } else {
            "<1m".into()
        };
    }
    let mins = secs / 60;
    let hours = mins / 60;
    let rem = mins % 60;
    if hours > 0 {
        if chinese {
            format!("{hours} 小时 {rem} 分")
        } else {
            format!("{hours}h {rem:02}m")
        }
    } else if chinese {
        format!("{mins} 分钟")
    } else {
        format!("{mins}m")
    }
}

pub fn format_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{:.1}s", d.as_secs_f64())
    }
}

/// Collapse control characters (newlines from logs, tabs from installers) into
/// spaces and truncate for one-line TUI surfaces.
pub fn one_line(value: &str, max: usize) -> String {
    let cleaned: String = value
        .chars()
        .map(|ch| {
            if ch == '\n' || ch == '\r' || ch == '\t' || ch.is_control() {
                ' '
            } else {
                ch
            }
        })
        .collect();
    truncate_chars(cleaned.trim(), max)
}

pub fn truncate_chars(value: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    use unicode_segmentation::UnicodeSegmentation;
    let count = value.graphemes(true).count();
    if count <= max {
        return value.to_string();
    }
    let mut out: String = value.graphemes(true).take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Same terminal cell model used by Ratatui: combining marks, ZWJ emoji and CJK.
pub fn display_width(value: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(value)
}

/// Truncate a string to fit within `max_cells` terminal columns, respecting
/// double-width CJK/emoji glyphs and appending `…` when trimmed.
pub fn truncate_width(value: &str, max_cells: usize) -> String {
    if max_cells == 0 {
        return String::new();
    }
    if display_width(value) <= max_cells {
        return value.to_string();
    }
    if max_cells == 1 {
        return "…".to_string();
    }
    let limit = max_cells - 1;
    let mut out = String::new();
    let mut used = 0usize;
    for ch in unicode_segmentation::UnicodeSegmentation::graphemes(value, true) {
        let w = display_width(ch);
        if used + w > limit {
            break;
        }
        out.push_str(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Truncate (if wider) and right-pad with spaces so the result occupies
/// exactly `cells` terminal columns. Safe for mixed ASCII + CJK text.
pub fn fit_width(value: &str, cells: usize) -> String {
    let trimmed = truncate_width(value, cells);
    pad_width(&trimmed, cells)
}

/// Pad a label to a terminal-cell width. Used for aligned key/value rows where
/// `format!` width counts chars and would misalign CJK text.
pub fn pad_width(value: &str, width: usize) -> String {
    let used = display_width(value);
    if used >= width {
        value.to_string()
    } else {
        format!("{value}{}", " ".repeat(width - used))
    }
}

/// Remove CSI/OSC escape sequences from process logs before rendering them.
pub fn strip_ansi(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            if ch == '\r' {
                continue;
            }
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            Some(']') => {
                let mut last = None;
                for next in chars.by_ref() {
                    if next == '\u{7}' || (last == Some('\u{1b}') && next == '\\') {
                        break;
                    }
                    last = Some(next);
                }
            }
            Some(_) | None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_helpers_are_stable() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(format_speed(2.0 * 1024.0 * 1024.0), "2.0 MiB/s");
        assert_eq!(format_eta(1024 * 1024, 1024.0 * 1024.0), "1s");
        assert_eq!(format_eta(1024, 0.0), "—");
        assert_eq!(format_playtime(0, false), "never");
        assert_eq!(format_playtime(30, true), "<1 分钟");
        assert_eq!(format_playtime(3660, false), "1h 01m");
        assert_eq!(truncate_chars("abcdef", 4), "abc…");
        assert_eq!(truncate_chars("abc", 4), "abc");
        assert_eq!(one_line("a\nb\tc", 10), "a b c");
        assert_eq!(format_duration(Duration::from_secs(65)), "1m 05s");
    }

    #[test]
    fn themes_cycle_and_round_trip() {
        assert_eq!(ThemeId::from_code("catppuccin"), ThemeId::Catppuccin);
        assert_eq!(ThemeId::from_code("tokyo-night"), ThemeId::TokyoNight);
        assert_eq!(ThemeId::from_code("nord"), ThemeId::Nord);
        assert_eq!(ThemeId::from_code("classic"), ThemeId::Classic);
        assert_eq!(ThemeId::from_code("unknown"), ThemeId::Emerald);
        let mut current = ThemeId::Emerald;
        for _ in 0..ThemeId::ALL.len() {
            let p = palette_for(current);
            assert_ne!(p.bg, p.text);
            current = current.next();
        }
        assert_eq!(current, ThemeId::Emerald);
        assert_eq!(ThemeId::Emerald.prev(), ThemeId::Classic);
    }

    #[test]
    fn ansi_and_carriage_returns_are_removed() {
        let dirty = "\u{1b}[32mhello\u{1b}[0m\r\nworld";
        assert_eq!(strip_ansi(dirty), "hello\nworld");
    }

    #[test]
    fn gradient_returns_one_span_per_char() {
        let p = palette();
        let spans = gradient_text_bg("hello", p.green, p.cyan, p.surface, 1.0, true);
        assert_eq!(spans.len(), 5);
        assert!(spans.iter().all(|span| span.style.fg.is_some()));
    }

    #[test]
    fn easing_is_bounded() {
        for t in [-1.0, 0.0, 0.25, 0.5, 1.0, 2.0] {
            assert!((0.0..=1.0).contains(&pulse(t, 3.0)));
        }
        assert!((ease_out_back(0.0) - 0.0).abs() < 1e-9);
        assert!((ease_out_back(1.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn small_text_has_contrast_on_both_panel_surfaces() {
        fn luminance(c: Color) -> f64 {
            let Color::Rgb(r, g, b) = c else {
                panic!("RGB palette required")
            };
            let linear = |v: u8| {
                let s = f64::from(v) / 255.;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }
        for p in [
            EMERALD_PALETTE,
            CATPPUCCIN_PALETTE,
            TOKYO_PALETTE,
            NORD_PALETTE,
            CLASSIC_PALETTE,
        ] {
            for fg in [p.text, p.text_dim, p.text_faint] {
                for bg in [p.surface, p.surface_alt] {
                    let contrast = (luminance(fg) + 0.05) / (luminance(bg) + 0.05);
                    assert!(contrast >= 4.5, "{fg:?} on {bg:?}: {contrast}");
                }
            }
        }
    }
    #[test]
    fn width_aware_truncate_and_fit_handle_cjk_and_edges() {
        assert_eq!(truncate_width("hello", 0), "");
        assert_eq!(truncate_width("hello", 1), "…");
        assert_eq!(truncate_width("hello", 5), "hello");
        assert_eq!(truncate_width("hello", 4), "hel…");
        // Each CJK char occupies 2 cells: "我的世界" is 8 cells.
        assert_eq!(display_width("我的世界"), 8);
        assert_eq!(display_width("e\u{301}👩‍💻矿"), 5);
        assert_eq!(truncate_width("👩‍💻矿工", 3), "👩‍💻…");
        let trimmed = truncate_width("我的世界服务器", 7);
        assert!(display_width(&trimmed) <= 7, "got {trimmed:?}");
        assert!(trimmed.ends_with('…'));
        // fit_width always produces exact cell width for mixed ASCII + CJK.
        let fitted_cjk = fit_width("生存服", 10);
        assert_eq!(display_width(&fitted_cjk), 10);
        let fitted_long = fit_width("超长中文服务器名称测试", 9);
        assert_eq!(display_width(&fitted_long), 9);
    }
}

#[cfg(test)]
mod terminal_color_tests {
    use super::*;
    use ratatui::{buffer::Buffer, layout::Rect};
    #[test]
    fn terminal_default_and_indexed_fallbacks_preserve_focus_without_rgb() {
        assert_eq!(
            TerminalColors::resolve("xterm-256color", "truecolor", true, false),
            TerminalColors::Mono
        );
        assert_eq!(
            TerminalColors::resolve("xterm-256color", "", false, false),
            TerminalColors::Indexed
        );
        assert_eq!(
            TerminalColors::resolve("screen", "24bit", false, false),
            TerminalColors::Rgb
        );
        assert_eq!(
            TerminalColors::resolve("vt100", "", false, false),
            TerminalColors::Mono
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        buf.set_string(
            0,
            0,
            "[1]",
            Style::default()
                .fg(Color::Rgb(255, 240, 203))
                .bg(Color::Rgb(30, 32, 34))
                .add_modifier(Modifier::UNDERLINED),
        );
        TerminalColors::Indexed.apply(&mut buf);
        assert!(buf.content.iter().all(|c| matches!(c.fg, Color::Indexed(_))
            && matches!(c.bg, Color::Indexed(_))
            && c.fg != c.bg));
        TerminalColors::Mono.apply(&mut buf);
        assert!(buf.content.iter().all(|c| c.fg == Color::Reset
            && c.bg == Color::Reset
            && c.modifier.contains(Modifier::UNDERLINED)));
    }
}
