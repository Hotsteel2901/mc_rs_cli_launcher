//! Shared modern drawing primitives: calm panels, pills, meters, progress bars
//! and text inputs backed by the active theme palette.

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;

use crate::tui::app::App;
use crate::tui::input::TextInput;
use crate::tui::theme;

/// Modern card container with calm, high-legibility borders (no manic neon pulse).
pub fn panel(
    title: impl Into<String>,
    accent: Color,
    focused: bool,
    _t: f64,
    bg: Color,
) -> Block<'static> {
    let p = theme::palette();
    let title = title.into();
    let border = if focused {
        theme::mix(accent, p.border_hi, 0.35)
    } else {
        p.border
    };
    let title_color = if focused {
        theme::mix(accent, p.text, 0.22)
    } else {
        p.text_dim
    };
    Block::default()
        .borders(Borders::TOP | Borders::LEFT | Borders::RIGHT)
        .border_type(BorderType::Plain)
        .border_style(Style::default().fg(border).bg(bg))
        .title(Line::from(vec![Span::styled(
            format!(" {} {title} ", if focused { "▰" } else { "·" }),
            Style::default()
                .fg(title_color)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        )]))
        .style(Style::default().fg(p.text).bg(bg))
}

/// Compact metric card block with subtle accent framing.
pub fn mini_panel(title: impl Into<String>, accent: Color, _t: f64) -> Block<'static> {
    let p = theme::palette();
    let title = title.into();
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(
            Style::default()
                .fg(theme::mix(accent, p.border, 0.65))
                .bg(p.surface),
        )
        .title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(theme::mix(accent, p.text, 0.25))
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().fg(p.text).bg(p.surface))
}

pub fn badge(text: impl Into<String>, color: Color, bg: Color) -> Span<'static> {
    let p = theme::palette();
    Span::styled(
        format!(" {} ", text.into()),
        Style::default()
            .fg(theme::mix(color, p.text, 0.14))
            .bg(theme::mix(bg, color, 0.22))
            .add_modifier(Modifier::BOLD),
    )
}

pub fn solid_badge(text: impl Into<String>, color: Color) -> Span<'static> {
    let p = theme::palette();
    Span::styled(
        format!(" {} ", text.into()),
        Style::default()
            .fg(p.bg)
            .bg(color)
            .add_modifier(Modifier::BOLD),
    )
}

pub fn soft_badge(text: impl Into<String>, color: Color, bg: Color) -> Span<'static> {
    let p = theme::palette();
    Span::styled(
        format!(" {} ", text.into()),
        Style::default()
            .fg(theme::mix(color, p.text, 0.18))
            .bg(bg)
            .add_modifier(Modifier::BOLD),
    )
}

/// Soft modern keycap hint (subtle elevated surface rather than harsh white blocks).
pub fn hint(key: &str, what: &str, bg: Color) -> Vec<Span<'static>> {
    let p = theme::palette();
    vec![
        Span::styled(
            format!(" {key} "),
            Style::default()
                .fg(p.text)
                .bg(p.surface_hi)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {what}  "), Style::default().fg(p.text_dim).bg(bg)),
    ]
}

/// Compact inline utilization bar (e.g. RAM allocation against host RAM).
pub fn meter_spans(ratio: f64, width: usize, color: Color, bg: Color) -> Vec<Span<'static>> {
    let p = theme::palette();
    if width == 0 {
        return Vec::new();
    }
    let filled = ((ratio.clamp(0.0, 1.0)) * width as f64).round() as usize;
    let empty = width.saturating_sub(filled);
    vec![
        Span::styled("━".repeat(filled), Style::default().fg(color).bg(bg)),
        Span::styled(
            "─".repeat(empty),
            Style::default().fg(theme::mix(p.border, bg, 0.35)).bg(bg),
        ),
    ]
}

/// Build a smooth block progress line. `ratio` is 0..1; `None` animates a
/// travelling highlight for work whose total size is unknown.
pub fn progress_spans(
    ratio: Option<f64>,
    width: u16,
    from: Color,
    to: Color,
    t: f64,
    bg: Color,
) -> Vec<Span<'static>> {
    let p = theme::palette();
    let width = width as usize;
    if width == 0 {
        return Vec::new();
    }
    let mut spans = Vec::with_capacity(width);
    match ratio {
        Some(ratio) => {
            let ratio = ratio.clamp(0.0, 1.0);
            let filled = ratio * width as f64;
            let full = filled.floor() as usize;
            let fraction = filled - full as f64;
            const PARTIALS: [&str; 8] = ["▏", "▎", "▍", "▌", "▋", "▊", "▉", ""];
            for index in 0..width {
                let shade = index as f64 / width.max(1) as f64;
                let color = theme::mix(from, to, shade);
                if index < full {
                    spans.push(Span::styled("█", Style::default().fg(color).bg(bg)));
                } else if index == full && fraction > 0.02 {
                    let partial = PARTIALS[(fraction * 8.0).floor() as usize % 8];
                    spans.push(Span::styled(
                        partial,
                        Style::default().fg(theme::brighten(color, 0.22)).bg(bg),
                    ));
                } else {
                    spans.push(Span::styled(
                        "░",
                        Style::default().fg(theme::mix(p.border, bg, 0.45)).bg(bg),
                    ));
                }
            }
        }
        None => {
            let head = ((t * 0.38) % 1.3 - 0.15) * width as f64;
            for index in 0..width {
                let distance = (index as f64 - head).abs();
                let color = if distance < 3.0 {
                    let intensity = 1.0 - distance / 3.0;
                    theme::mix(p.border, to, 0.35 + intensity * 0.65)
                } else if (index as f64 - head) < -3.0 && (index as f64 - head) > -10.0 {
                    theme::mix(p.border, from, 0.22)
                } else {
                    theme::mix(p.border, bg, 0.5)
                };
                spans.push(Span::styled(
                    if distance < 3.0 { "█" } else { "░" },
                    Style::default().fg(color).bg(bg),
                ));
            }
        }
    }
    spans
}

/// A single-line input with a blinking block caret and horizontal scrolling.
pub fn input_line(
    input: &TextInput,
    width: u16,
    focused: bool,
    _t: f64,
    bg: Color,
    placeholder: &str,
) -> Line<'static> {
    use unicode_segmentation::UnicodeSegmentation;
    let p = theme::palette();
    let cells = width as usize;
    if cells == 0 {
        return Line::default();
    }
    let mut room = cells - usize::from(focused);
    let graphemes: Vec<_> = input.value().graphemes(true).collect();
    let cursor = input.cursor().min(graphemes.len());
    let (mut l, mut r) = (cursor, cursor);
    // Expand around the caret instead of clipping it off the right side on CJK input.
    while room > 0 {
        let old = (l, r);
        if l > 0 {
            let cost = theme::display_width(graphemes[l - 1]);
            if cost <= room {
                l -= 1;
                room -= cost
            }
        }
        if r < graphemes.len() {
            let cost = theme::display_width(graphemes[r]);
            if cost <= room {
                r += 1;
                room -= cost
            }
        }
        if old == (l, r) {
            break;
        }
    }
    let text = Style::default().fg(p.text).bg(bg);
    let mut line = vec![Span::styled(graphemes[l..cursor].concat(), text)];
    if focused {
        line.push(Span::styled(
            "▏",
            Style::default()
                .fg(p.green)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ))
    }
    if graphemes.is_empty() {
        line.push(Span::styled(
            theme::truncate_width(placeholder, room),
            Style::default().fg(p.text_dim).bg(bg),
        ));
    } else {
        line.push(Span::styled(graphemes[cursor..r].concat(), text))
    }
    Line::from(line)
}
pub fn centered_rect(area: Rect, width_percent: u16, max_width: u16, height: u16) -> Rect {
    let width = (area.width as u32 * width_percent as u32 / 100)
        .max(20)
        .min(max_width as u32)
        .min(area.width as u32) as u16;
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    }
}

pub fn empty_state(
    frame: &mut Frame,
    area: Rect,
    icon: &str,
    title: &str,
    lines: &[&str],
    accent: Color,
    _t: f64,
) {
    let p = theme::palette();
    let body = area.inner(ratatui::layout::Margin {
        horizontal: 2,
        vertical: 1,
    });
    if body.height < 3 {
        return;
    }
    let mut content = vec![
        Line::from(vec![Span::styled(
            icon.to_string(),
            Style::default()
                .fg(theme::mix(accent, p.text, 0.15))
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(""),
        Line::from(vec![Span::styled(
            title.to_string(),
            Style::default()
                .fg(p.text)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        )]),
    ];
    for line in lines {
        content.push(Line::from(vec![Span::styled(
            line.to_string(),
            Style::default().fg(p.text_dim).bg(p.surface),
        )]));
    }
    let paragraph = Paragraph::new(content)
        .alignment(Alignment::Center)
        .style(Style::default().bg(p.surface));
    frame.render_widget(paragraph, body);
}

pub fn account_name(app: &App) -> String {
    app.current_account()
        .map(|account| account.username.clone())
        .unwrap_or_else(|| "no account".into())
}

/// Softly dim existing terminal cells behind a modal so the user keeps spatial
/// context of the screen underneath without sacrificing modal contrast.
pub fn dim_backdrop(buf: &mut Buffer, area: Rect, bg: Color) {
    let area = area.intersection(buf.area);
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            let cell = &mut buf[(x, y)];
            let fg = match cell.fg {
                Color::Rgb(..) => theme::mix(cell.fg, bg, 0.72),
                _ => theme::mix(theme::palette().text_faint, bg, 0.72),
            };
            let cell_bg = match cell.bg {
                Color::Rgb(..) => theme::mix(cell.bg, bg, 0.78),
                _ => bg,
            };
            cell.set_fg(fg).set_bg(cell_bg);
        }
    }
}

/// Responsive master-detail layout: side-by-side on medium/wide terminals
/// (`>= 76` columns) and cleanly stacked vertically on narrow terminals so
/// neither pane collapses into unreadable slivers.
pub fn split_master_detail(area: Rect, left_pct: u16) -> (Rect, Rect) {
    if area.width >= 76 || area.height < 12 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(left_pct),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .split(area);
        (cols[0], cols[2])
    } else {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(52), Constraint::Min(6)])
            .split(area);
        (rows[0], rows[1])
    }
}

/// Compact selection position indicator (`3/18`) for scrollable lists.
pub fn scroll_tag(selected: usize, total: usize) -> String {
    if total == 0 {
        "0".to_string()
    } else {
        format!("{}/{total}", (selected + 1).min(total))
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;
    #[test]
    fn caret_stays_visible_and_lines_never_exceed_the_viewport() {
        for text in ["", "矿工🧑‍💻e\u{301}测试路径-AB", "ABCDEFGHIJK"] {
            let mut input = TextInput::new(text);
            for _ in 0..15 {
                for width in 1..=22 {
                    let line = input_line(&input, width, true, 0.41, Color::Reset, "中文占位符");
                    assert!(line.width() <= width as usize);
                    assert!(line.spans.iter().any(|s| s.content == "▏"));
                }
                input.left();
            }
        }
    }
}
