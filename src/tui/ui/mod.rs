//! Frame composition: chrome, splash, dashboard, overlays and notifications.

mod modals;
mod screens;
mod widgets;

use std::cell::RefCell;
use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Sparkline};
use ratatui::Frame;

use crate::tui::app::{App, ContentKind, JobView, LogLine, MouseAction, Screen, SearchFocus};
use crate::tui::config::UxMode;
use crate::tui::i18n;
use crate::tui::jobs::LogLevel;
use crate::tui::theme;
use crate::tui::ui::widgets::{account_name, badge, centered_rect, hint, meter_spans, panel};

#[derive(Clone, Copy)]
struct Hitbox {
    rect: Rect,
    action: MouseAction,
}

thread_local! {
    static MOUSE_HITBOXES: RefCell<Vec<Hitbox>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn reset_mouse_hitboxes() {
    MOUSE_HITBOXES.with(|boxes| boxes.borrow_mut().clear());
}

pub(crate) fn register_mouse(rect: Rect, action: MouseAction) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    MOUSE_HITBOXES.with(|boxes| boxes.borrow_mut().push(Hitbox { rect, action }));
}

/// Topmost registered action under a terminal cell, if any.
pub(crate) fn mouse_action_at(column: u16, row: u16) -> Option<MouseAction> {
    MOUSE_HITBOXES.with(|boxes| {
        boxes
            .borrow()
            .iter()
            .rev()
            .find(|hitbox| {
                let rect = hitbox.rect;
                column >= rect.x
                    && column < rect.x + rect.width
                    && row >= rect.y
                    && row < rect.y + rect.height
            })
            .map(|hitbox| hitbox.action)
    })
}

pub fn render(frame: &mut Frame, app: &mut App) {
    reset_mouse_hitboxes();
    theme::set_theme(app.theme_id());
    let p = theme::palette();
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    frame.render_widget(
        Block::default().style(Style::default().fg(p.text).bg(p.bg)),
        area,
    );
    if area.width < 52 || area.height < 16 {
        render_too_small(frame, area, app);
        return;
    }
    if app.splash_active() {
        render_splash(frame, area, app);
        return;
    }

    let t = if app.settings.reduced_motion {
        0.0
    } else {
        app.anim_time()
    };
    let compact = area.width < 96;
    let job_visible = app.job.is_some() && app.show_job_panel;
    let mut constraints = vec![
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(6),
        Constraint::Length(2),
    ];
    if compact {
        constraints.insert(2, Constraint::Length(1));
    }
    if job_visible {
        constraints.insert(
            if compact { 4 } else { 3 },
            Constraint::Length(if area.height < 22 || area.width < 76 {
                5
            } else {
                7
            }),
        );
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let mut index = 0;
    let header_area = chunks[index];
    index += 1;
    let rule_area = chunks[index];
    index += 1;
    let tabs_area = if compact {
        let extra = chunks[index];
        index += 1;
        Some(extra)
    } else {
        None
    };
    let body_area = chunks[index];
    index += 1;
    let job_area = if job_visible {
        let extra = chunks[index];
        index += 1;
        Some(extra)
    } else {
        None
    };
    let footer_area = chunks[index];

    render_header(frame, app, header_area, t);
    render_rule(frame, rule_area);
    if let Some(tabs) = tabs_area {
        render_tabs(frame, app, tabs);
    }

    let content_area = if compact {
        body_area
    } else {
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(23),
                Constraint::Length(1),
                Constraint::Min(24),
            ])
            .split(body_area);
        render_sidebar(frame, app, columns[0], t);
        columns[2]
    };

    if app.search.open {
        screens::render_search(frame, app, content_area, t);
    } else {
        screens::render_screen(frame, app, content_area, t);
    }

    if let Some(job_area) = job_area {
        render_job_panel(frame, app, job_area, t);
    }
    render_footer(frame, app, footer_area, t);
    render_particles(frame, app, content_area);
    render_toasts(frame, app, area, t);
    if app.modal.is_some() {
        modals::render(frame, app, area, t);
    }
}

fn render_header(frame: &mut Frame, app: &App, area: Rect, _t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    frame.render_widget(Block::default().style(Style::default().bg(p.surface)), area);
    let left_width = if area.width >= 100 {
        38
    } else if area.width >= 72 {
        32
    } else {
        area.width.saturating_sub(24).max(14)
    };
    let right_width = if area.width >= 100 {
        48
    } else {
        area.width.saturating_sub(left_width).saturating_sub(1)
    };
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(left_width),
            Constraint::Min(0),
            Constraint::Length(right_width),
        ])
        .split(area);

    let mode = app.ux_mode();
    let mode_color = match mode {
        UxMode::Guided => p.gold,
        UxMode::Standard => p.cyan,
        UxMode::Expert => p.purple,
    };
    let mut brand_spans = vec![
        Span::styled(
            " ◆ ",
            Style::default()
                .fg(p.green)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "Hot-RS",
            Style::default()
                .fg(p.text)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("-Launcher", Style::default().fg(p.text_dim).bg(p.surface)),
    ];
    if left_width >= 30 {
        brand_spans.push(Span::styled(
            format!(" v{}", env!("CARGO_PKG_VERSION")),
            Style::default().fg(p.text_faint).bg(p.surface),
        ));
    }
    if left_width >= 36 {
        brand_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
        brand_spans.push(badge(mode.badge(lang), mode_color, p.surface));
    }
    frame.render_widget(
        Paragraph::new(Line::from(brand_spans)).style(Style::default().bg(p.surface)),
        chunks[0],
    );

    // Center active instance context pill on wider terminals
    if chunks[1].width >= 14 {
        let mut mid = Vec::new();
        if let Some(version) = app.settings.active_version.as_deref() {
            mid.push(Span::styled(
                "● ",
                Style::default().fg(p.cyan).bg(p.surface),
            ));
            mid.push(Span::styled(
                theme::truncate_width(version, 18),
                Style::default()
                    .fg(p.text)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ));
            if let Some(loader) = app.active_loader() {
                mid.push(Span::styled(
                    format!(" · {loader}"),
                    Style::default().fg(p.purple).bg(p.surface),
                ));
            }
        } else {
            mid.push(Span::styled(
                lang.pick("CLI-ONLY · no instance", "纯终端 · 暂无实例"),
                Style::default().fg(p.text_faint).bg(p.surface),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(mid))
                .alignment(Alignment::Center)
                .style(Style::default().bg(p.surface)),
            chunks[1],
        );
    }

    let has_account = app.current_account().is_some();
    let mut right: Vec<Span<'static>> = vec![
        Span::styled(
            if has_account { "● " } else { "○ " },
            Style::default()
                .fg(if has_account { p.green } else { p.red })
                .bg(p.surface),
        ),
        Span::styled(
            if has_account {
                theme::truncate_width(&account_name(app), 16)
            } else {
                lang.pick("no account", "无账号").to_string()
            },
            Style::default()
                .fg(if has_account { p.text } else { p.text_dim })
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if area.width >= 76 {
        right.push(Span::styled(
            format!(
                "  ·  {}",
                match app.settings.source.as_str() {
                    "official" => lang.pick("official", "官方"),
                    "bmcl" => "BMCL",
                    _ => lang.pick("auto", "自动"),
                }
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        ));
    }
    if area.width >= 88 {
        right.push(Span::styled("  ", Style::default().bg(p.surface)));
        right.push(Span::styled(
            " ⌘ Ctrl+P ",
            Style::default()
                .fg(p.cyan)
                .bg(p.surface_hi)
                .add_modifier(Modifier::BOLD),
        ));
        let palette_w = 11u16.min(chunks[2].width);
        register_mouse(
            Rect {
                x: chunks[2].x + chunks[2].width.saturating_sub(palette_w),
                y: chunks[2].y,
                width: palette_w,
                height: 1,
            },
            MouseAction::OpenPalette,
        );
    }
    frame.render_widget(
        Paragraph::new(Line::from(right))
            .alignment(Alignment::Right)
            .style(Style::default().bg(p.surface)),
        chunks[2],
    );
}

/// Calm, architectural hairline separator tinted with the active theme accent.
fn render_rule(frame: &mut Frame, area: Rect) {
    let p = theme::palette();
    let width = area.width as usize;
    let mut spans = Vec::with_capacity(width);
    for index in 0..width {
        let pos = index as f64 / width.max(1) as f64;
        let accent = theme::mix(p.green, p.cyan, pos);
        let color = theme::mix(p.border, accent, 0.28);
        spans.push(Span::styled("─", Style::default().fg(color).bg(p.bg)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_tabs(frame: &mut Frame, app: &App, area: Rect) {
    let p = theme::palette();
    frame.render_widget(
        Block::default().style(Style::default().bg(p.surface_alt)),
        area,
    );
    // Below 72 columns, nine translated names otherwise run into one another.
    // Keep every number clickable; expand the current page and show the cycle key.
    let narrow = area.width < 72;
    let nav_width = if narrow { area.width - 12 } else { area.width };
    let active_width = if narrow { nav_width - 8 * 3 } else { 0 };
    let mut x = area.x;
    for (index, screen) in Screen::ALL.into_iter().enumerate() {
        let active = screen == app.screen;
        let width = if narrow {
            if active {
                active_width
            } else {
                3
            }
        } else {
            let i = index as u16;
            (i + 1) * nav_width / 9 - i * nav_width / 9
        };
        let cell = Rect::new(x, area.y, width, 1);
        x += width;
        let color = screen_color(screen);
        let style = if active {
            Style::default()
                .bg(theme::mix(p.surface_alt, color, 0.18))
                .fg(p.text)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(p.text_dim).bg(p.surface_alt)
        };
        let name = screen.title(app.lang());
        let num = screen.shortcut();
        let label = if narrow {
            if active {
                format!("[{num} {name}]")
            } else {
                num.to_string()
            }
        } else {
            let short = [
                "Home", "Vers", "Mods", "Data", "Acct", "Pref", "Logs", "Info", "Tool",
            ];
            let name = if theme::display_width(name) + 4 <= width as usize {
                name
            } else {
                short[index]
            };
            if active {
                format!("[{num} {name}]")
            } else {
                format!("{num} {name}")
            }
        };
        frame.render_widget(
            Paragraph::new(label)
                .alignment(Alignment::Center)
                .style(style),
            cell,
        );
        register_mouse(cell, MouseAction::Nav(screen));
    }
    if narrow {
        frame.render_widget(
            Paragraph::new(app.lang().pick("Tab → next", "Tab → 下页"))
                .alignment(Alignment::Center)
                .style(Style::default().fg(p.text_dim).bg(p.surface_alt)),
            Rect::new(x, area.y, 12, 1),
        );
    }
}

fn render_sidebar(frame: &mut Frame, app: &App, area: Rect, _t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(p.border).bg(p.surface))
        .style(Style::default().fg(p.text).bg(p.surface));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 8 || inner.height < 8 {
        return;
    }

    let show_brand = inner.height >= 17;
    let brand_height = if show_brand { 3 } else { 0 };
    let footer_height = if inner.height >= 15 { 4 } else { 0 };
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(brand_height),
            Constraint::Min(9),
            Constraint::Length(footer_height),
        ])
        .split(inner);

    if show_brand {
        let brand_lines = vec![
            Line::from(vec![
                Span::styled(
                    " ◈ ",
                    Style::default()
                        .fg(p.green)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "HOT-RS",
                    Style::default()
                        .fg(p.text)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" CLI", Style::default().fg(p.cyan).bg(p.surface)),
            ]),
            Line::from(vec![Span::styled(
                format!("   {}", lang.pick("terminal-native", "纯终端启动器")),
                Style::default().fg(p.text_faint).bg(p.surface),
            )]),
            Line::from(vec![Span::styled(
                "─".repeat(inner.width as usize),
                Style::default()
                    .fg(theme::mix(p.border, p.surface, 0.35))
                    .bg(p.surface),
            )]),
        ];
        frame.render_widget(
            Paragraph::new(brand_lines).style(Style::default().bg(p.surface)),
            sections[0],
        );
    }

    // Grouped modern navigation rail
    let nav_area = sections[1];
    let show_groups = nav_area.height >= 15;
    let groups: [(&str, &[Screen]); 3] = [
        (
            lang.pick("PLAY", "游玩"),
            &[Screen::Dashboard, Screen::Versions],
        ),
        (
            lang.pick("CONTENT", "内容"),
            &[Screen::Mods, Screen::Content, Screen::Accounts],
        ),
        (
            lang.pick("SYSTEM", "系统"),
            &[Screen::Tools, Screen::Settings, Screen::Logs, Screen::About],
        ),
    ];

    let mut y = nav_area.y;
    let bottom = nav_area.y + nav_area.height;
    for (group_idx, (group_label, screens)) in groups.iter().enumerate() {
        if show_groups {
            if group_idx > 0 && y < bottom && nav_area.height >= 17 {
                y += 1;
            }
            if y >= bottom {
                break;
            }
            frame.render_widget(
                Paragraph::new(Line::from(vec![Span::styled(
                    format!("  {group_label}"),
                    Style::default()
                        .fg(p.text_faint)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                )]))
                .style(Style::default().bg(p.surface)),
                Rect {
                    x: nav_area.x,
                    y,
                    width: nav_area.width,
                    height: 1,
                },
            );
            y += 1;
        }
        for screen in *screens {
            if y >= bottom {
                break;
            }
            let active = *screen == app.screen;
            let row = Rect {
                x: nav_area.x,
                y,
                width: nav_area.width,
                height: 1,
            };
            let color = screen_color(*screen);
            let bg = if active {
                theme::mix(p.surface, color, 0.16)
            } else {
                p.surface
            };
            frame.render_widget(Block::default().style(Style::default().bg(bg)), row);
            let title = screen.title(lang);
            let badge_info: Option<(String, Color)> = match screen {
                Screen::Mods if !app.mod_updates.is_empty() => {
                    Some((format!("↑{}", app.mod_updates.len()), p.gold))
                }
                Screen::Versions if !app.versions.is_empty() => {
                    Some((format!("{}", app.versions.len()), p.text_faint))
                }
                Screen::Logs => {
                    let errs = app
                        .logs
                        .iter()
                        .filter(|entry| entry.level == LogLevel::Error)
                        .count();
                    (errs > 0).then(|| (format!("!{errs}"), p.red))
                }
                _ => None,
            };
            let key_str = format!("[{}] ", screen.shortcut());
            let mut spans = vec![
                Span::styled(
                    if active { "▌" } else { " " },
                    Style::default().fg(color).bg(bg),
                ),
                Span::styled(
                    format!(" {} ", screen.icon()),
                    Style::default()
                        .fg(if active { color } else { p.text_faint })
                        .bg(bg)
                        .add_modifier(if active {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    title,
                    Style::default()
                        .fg(if active { p.text } else { p.text_dim })
                        .bg(bg)
                        .add_modifier(if active {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ];
            let used = 4 + theme::display_width(title);
            let badge_w = badge_info
                .as_ref()
                .map(|(txt, _)| theme::display_width(txt) + 1)
                .unwrap_or(0);
            if used + badge_w + key_str.len() < row.width as usize {
                spans.push(Span::styled(
                    " ".repeat(row.width as usize - used - badge_w - key_str.len()),
                    Style::default().bg(bg),
                ));
                if let Some((txt, bcol)) = badge_info {
                    spans.push(Span::styled(
                        format!("{txt} "),
                        Style::default()
                            .fg(bcol)
                            .bg(bg)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                spans.push(Span::styled(
                    key_str,
                    Style::default()
                        .fg(if active { color } else { p.text_faint })
                        .bg(bg),
                ));
            } else if used + key_str.len() < row.width as usize {
                spans.push(Span::styled(
                    " ".repeat(row.width as usize - used - key_str.len()),
                    Style::default().bg(bg),
                ));
                spans.push(Span::styled(
                    key_str,
                    Style::default()
                        .fg(if active { color } else { p.text_faint })
                        .bg(bg),
                ));
            }
            frame.render_widget(
                Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
                row,
            );
            register_mouse(row, MouseAction::Nav(*screen));
            y += 1;
        }
    }

    if footer_height > 0 && sections[2].height > 0 {
        let footer = sections[2];
        let version = app
            .settings
            .active_version
            .clone()
            .unwrap_or_else(|| "—".into());
        let loader = app
            .active_loader()
            .unwrap_or_else(|| lang.pick("Vanilla", "原版").into());
        let ram_ratio = app
            .host_memory_mb
            .filter(|host| *host > 0)
            .map(|host| app.settings.ram_mb as f64 / host as f64)
            .unwrap_or(0.25);
        let ram_color = if ram_ratio > 0.75 { p.gold } else { p.green };
        let bar_w = footer.width.saturating_sub(11) as usize;
        let mut ram_line = vec![
            Span::styled(" RAM ", Style::default().fg(p.text_faint).bg(p.surface)),
            Span::styled(
                format!("{:<6}", app.settings.ram_label()),
                Style::default().fg(p.text_dim).bg(p.surface),
            ),
        ];
        ram_line.extend(meter_spans(ram_ratio, bar_w.min(8), ram_color, p.surface));
        let lines = vec![
            Line::from(vec![Span::styled(
                "─".repeat(footer.width as usize),
                Style::default()
                    .fg(theme::mix(p.border, p.surface, 0.35))
                    .bg(p.surface),
            )]),
            Line::from(ram_line),
            Line::from(vec![
                Span::styled(" ◆ ", Style::default().fg(p.cyan).bg(p.surface)),
                Span::styled(
                    theme::truncate_width(&version, 8),
                    Style::default().fg(p.text_dim).bg(p.surface),
                ),
                Span::styled(
                    format!(" · {}", theme::truncate_width(&loader, 7)),
                    Style::default().fg(p.purple).bg(p.surface),
                ),
            ]),
            Line::from(vec![
                Span::styled(" ✧ ", Style::default().fg(p.gold).bg(p.surface)),
                Span::styled(
                    theme::truncate_width(app.theme_id().label(lang), 10),
                    Style::default().fg(p.text_faint).bg(p.surface),
                ),
                Span::styled(
                    format!(" · {}", app.ux_mode().badge(lang)),
                    Style::default().fg(p.text_faint).bg(p.surface),
                ),
            ]),
        ];
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(p.surface)),
            footer,
        );
    }
}

fn render_footer(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    frame.render_widget(Block::default().style(Style::default().bg(p.surface)), area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(area);

    let lang = app.lang();
    let mut spans: Vec<Span<'static>> = Vec::new();
    if matches!(app.modal, Some(crate::tui::app::Modal::Help { .. })) {
        spans.extend(hint("↑↓", lang.pick("scroll", "滚动"), p.surface));
        spans.extend(hint("Home/End", lang.pick("jump", "首尾"), p.surface));
        spans.extend(hint("Esc", lang.pick("close", "关闭"), p.surface));
    } else if app.modal.is_some() {
        spans.extend(hint("↑↓", lang.pick("move", "移动"), p.surface));
        spans.extend(hint("enter", lang.pick("confirm", "确认"), p.surface));
        spans.extend(hint("esc", lang.pick("close", "关闭"), p.surface));
    } else if app.inline_filter_active() && !app.search.open {
        spans.extend(hint("↑↓", lang.pick("select", "选择"), p.surface));
        spans.extend(hint("Enter", lang.pick("keep", "保留"), p.surface));
        spans.extend(hint("Esc", lang.pick("clear", "清除"), p.surface));
    } else if app.search.open {
        if app.search.detail.open {
            spans.extend(hint("↑↓", lang.pick("version", "选版本"), p.surface));
            spans.extend(hint("enter", lang.pick("install", "安装"), p.surface));
            spans.extend(hint("R", lang.pick("★ rec", "★ 推荐"), p.surface));
            spans.extend(hint("m/l/c/s/a", lang.pick("filter", "筛选"), p.surface));
            spans.extend(hint("d/g", lang.pick("dep", "依赖"), p.surface));
            spans.extend(hint("esc", lang.pick("back", "返回"), p.surface));
        } else {
            match app.search.focus {
                SearchFocus::Input => {
                    spans.extend(hint("type", lang.pick("query", "查询"), p.surface));
                    spans.extend(hint("enter", lang.pick("search", "搜索"), p.surface));
                    spans.extend(hint("tab", lang.pick("results", "结果"), p.surface));
                }
                SearchFocus::Results => {
                    spans.extend(hint("↑↓", lang.pick("select", "选择"), p.surface));
                    spans.extend(hint("enter", lang.pick("detail", "详情"), p.surface));
                    spans.extend(hint("I", lang.pick("quick install", "快捷安装"), p.surface));
                    spans.extend(hint("t", lang.pick("type", "切类型"), p.surface));
                    spans.extend(hint("o", lang.pick("web", "网页"), p.surface));
                }
            }
            spans.extend(hint("esc", lang.pick("close", "关闭"), p.surface));
        }
    } else {
        let mut items: Vec<(&str, &str)> = Vec::new();
        if let Some(job) = app.job.as_ref().filter(|job| job.is_running()) {
            if !job.cancel_requested {
                items.push(("c", lang.pick("cancel", "取消")));
            }
            items.push((
                "j",
                if app.show_job_panel {
                    lang.pick("hide", "收起")
                } else {
                    lang.pick("task", "任务")
                },
            ));
        } else if app.job.as_ref().is_some_and(|job| job.finished.is_some()) {
            if app.job.as_ref().is_some_and(|j| j.retry_target().is_some()) {
                items.push(("F5", lang.pick("retry", "重试")));
            }
            items.push(("esc", lang.pick("dismiss", "关闭")));
        }
        items.extend(match app.screen {
            Screen::Dashboard if app.job.as_ref().is_some_and(JobView::is_running) => vec![
                ("l", lang.pick("activity", "活动")),
                ("2", lang.pick("instances", "实例")),
            ],
            Screen::Dashboard => vec![
                (
                    "enter",
                    if app.versions.is_empty() {
                        lang.pick("install", "下载版本")
                    } else if app.current_version().is_none() {
                        lang.pick("select", "选择实例")
                    } else if app.current_account().is_none() {
                        lang.pick("accounts", "添加账号")
                    } else {
                        lang.pick("play", "启动")
                    },
                ),
                ("n", lang.pick("new", "下载")),
                ("C", "CurseForge"),
                ("i", lang.pick("loader", "加载器")),
                ("s", lang.pick("mods", "模组")),
                ("t/d", lang.pick("speed/doc", "测速/诊断")),
            ],
            Screen::Versions => vec![
                ("v", lang.pick("active", "选用")),
                ("enter", lang.pick("play", "启动")),
                ("f", lang.pick("filter", "筛选")),
                ("o", lang.pick("options", "选项")),
                ("K", lang.pick("config", "配置")),
                ("L", lang.pick("logs", "日志")),
                ("I/B", lang.pick("pack/bak", "导入/备份")),
            ],
            Screen::Mods => vec![
                ("C", "CurseForge"),
                ("space", lang.pick("toggle", "启停")),
                ("f", lang.pick("filter", "筛选")),
                ("E/D", lang.pick("all on/off", "全开/全关")),
                ("s", lang.pick("browse", "浏览")),
                ("u/U", lang.pick("updates", "更新")),
                ("O", lang.pick("optimize", "优化")),
            ],
            Screen::Content => match app.content_kind {
                ContentKind::Saves => vec![
                    ("t", lang.pick("tab", "切换")),
                    ("enter", lang.pick("backup", "备份")),
                    ("i", lang.pick("import", "导入")),
                    ("x", lang.pick("delete", "删除")),
                    ("o", lang.pick("folder", "目录")),
                ],
                ContentKind::ResourcePacks | ContentKind::Shaders => vec![
                    ("C", "CurseForge"),
                    ("t", lang.pick("tab", "切换")),
                    ("d", lang.pick("browse", "浏览")),
                    ("space", lang.pick("toggle", "启停")),
                    ("i", lang.pick("import", "导入")),
                    ("x", lang.pick("delete", "删除")),
                ],
            },
            Screen::Accounts if app.accounts.is_empty() => vec![
                ("m", lang.pick("MS", "微软")),
                ("i", lang.pick("ID", "应用ID")),
                ("a", lang.pick("offline", "离线")),
                ("y", lang.pick("external", "外置")),
            ],
            Screen::Accounts => vec![
                ("m", lang.pick("MS", "微软")),
                ("i", lang.pick("ID", "应用ID")),
                ("y/Y", lang.pick("ext.", "外置")),
                ("a", lang.pick("offline", "离线")),
                ("d", lang.pick("default", "默认")),
                ("x", lang.pick("logout", "登出")),
            ],
            Screen::Settings => vec![
                ("↑↓", lang.pick("field", "选项")),
                ("←→", lang.pick("change", "调整")),
                ("enter", lang.pick("edit", "编辑")),
                ("a", lang.pick("auto RAM", "推荐内存")),
                ("R", lang.pick("reset", "重置")),
            ],
            Screen::Logs => vec![
                ("↑↓", lang.pick("scroll", "滚动")),
                ("/", lang.pick("filter", "筛选")),
                ("e", lang.pick("level", "级别")),
                ("f", lang.pick("follow", "跟随")),
                ("w", lang.pick("export", "导出")),
                ("c", lang.pick("clear", "清空")),
            ],
            Screen::About => vec![
                ("g", lang.pick("github", "github")),
                ("b", lang.pick("codeberg", "codeberg")),
            ],
            Screen::Tools => vec![
                ("↑↓", lang.pick("select", "选择")),
                ("enter", lang.pick("run", "运行")),
                ("d/t", lang.pick("doc/speed", "诊断/测速")),
                ("S/L", lang.pick("ping/log", "测服/日志")),
                ("u", lang.pick("stats", "占用")),
            ],
        });
        let budget = area.width.saturating_sub(20) as usize;
        let mut used = 0usize;
        for (key, what) in items {
            let cost = theme::display_width(key) + theme::display_width(what) + 5;
            if used + cost > budget {
                continue;
            }
            spans.extend(hint(key, what, p.surface));
            used += cost;
        }
        let palette = lang.pick("palette", "命令");
        if used + theme::display_width(palette) + 11 <= budget {
            spans.extend(hint("ctrl+p", palette, p.surface));
        }
        spans.extend(hint("?", lang.pick("help", "帮助"), p.surface));
        spans.extend(hint("q", lang.pick("quit", "退出"), p.surface));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(p.surface)),
        chunks[0],
    );

    let status = app.job_status_label();
    let status_color = app.job_status_color();
    let mut left_spans = vec![
        Span::styled(
            if app.job.as_ref().is_some_and(JobView::is_running) {
                format!(" {} ", theme::spinner(app.frame))
            } else {
                " ● ".to_string()
            },
            Style::default()
                .fg(status_color)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            status,
            Style::default()
                .fg(status_color)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if area.width >= 80 && app.job.is_none() {
        left_spans.push(Span::styled(
            format!(
                "  {}",
                theme::truncate_width(
                    &app.game_dir.display().to_string(),
                    area.width.saturating_sub(58) as usize
                )
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        ));
    }
    let left = Line::from(left_spans);
    let clock = utc_clock();
    let right_spans = if area.width >= 80 && app.job.is_none() {
        vec![
            Span::styled(
                format!(
                    "{} · {}  ·  ",
                    app.theme_id().label(lang),
                    app.ux_mode().badge(lang),
                ),
                Style::default().fg(p.text_faint).bg(p.surface),
            ),
            Span::styled(
                format!(
                    "↻ {} min  ·  {clock}",
                    app.session_start.elapsed().as_secs() / 60
                ),
                Style::default().fg(p.text_dim).bg(p.surface),
            ),
        ]
    } else {
        vec![Span::styled(
            clock,
            Style::default().fg(p.text_dim).bg(p.surface),
        )]
    };
    let bottom = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(12),
            Constraint::Length(if app.job.is_some() {
                if area.width < 68 {
                    0
                } else {
                    12
                }
            } else if area.width >= 80 {
                44
            } else {
                12
            }),
        ])
        .split(chunks[1]);
    frame.render_widget(
        Paragraph::new(left).style(Style::default().bg(p.surface)),
        bottom[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(right_spans))
            .alignment(Alignment::Right)
            .style(Style::default().bg(p.surface)),
        bottom[1],
    );
    let _ = t;
}

fn failure_hint(error: &str, lang: i18n::Lang) -> (String, &'static str) {
    let lower = error.to_ascii_lowercase();
    let status = |code: &str| {
        lower.contains(&format!("http {code}"))
            || lower.contains(&format!("status {code}"))
            || lower.contains(&format!("status code {code}"))
    };
    let (why, next) = if status("403") {
        (
            lang.pick("HTTP 403 · access denied", "HTTP 403 · 服务端拒绝访问"),
            lang.pick(
                "Check permission and source before retrying.",
                "请先核对下载权限和来源，再决定是否重试。",
            ),
        )
    } else if status("429") {
        (
            lang.pick("HTTP 429 · rate limited", "HTTP 429 · 请求过于频繁"),
            lang.pick(
                "Wait for the server's retry window.",
                "请等待服务端限流窗口结束。",
            ),
        )
    } else if status("404") {
        (
            lang.pick("HTTP 404 · file unavailable", "HTTP 404 · 文件不可用"),
            lang.pick("Check the version and source.", "请检查目标版本与下载源。"),
        )
    } else if lower.contains("checksum")
        || lower.contains("hash mismatch")
        || lower.contains("sha1 mismatch")
        || lower.contains("sha-1 mismatch")
    {
        (
            lang.pick("Integrity check failed", "完整性校验失败"),
            lang.pick(
                "Check the source; do not skip verification.",
                "核对文件来源，不要跳过校验。",
            ),
        )
    } else if lower.contains("timed out") || lower.contains("timeout") {
        (
            lang.pick("Network timeout", "网络超时"),
            lang.pick(
                "Check the connection or proxy, then retry.",
                "检查网络或代理后再重试。",
            ),
        )
    } else {
        return (
            theme::one_line(error, 400),
            lang.pick("Open Activity for context.", "打开活动页查看上下文。"),
        );
    };
    (why.to_string(), next)
}

fn render_job_panel(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let Some(job) = app.job.as_ref() else {
        return;
    };
    let p = theme::palette();
    let lang = app.lang();
    let (status_color, status_text) = match &job.finished {
        None if job.cancel_requested => (p.gold, lang.pick("CANCELLING", "正在取消")),
        None => (p.gold, lang.pick("RUNNING", "进行中")),
        Some(Ok(_)) => (p.green, lang.pick("COMPLETE", "完成")),
        Some(Err(_)) if job.retry_version.is_some() => {
            (p.red, lang.pick("STOPPED · F5 retry", "已停止 · F5 重试"))
        }
        Some(Err(_)) => (p.red, lang.pick("FAILED", "失败")),
    };
    let block = panel(
        format!("{} · {}", status_text, job.title),
        status_color,
        job.finished.is_none(),
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 20 {
        return;
    }
    if let Some(Err(error)) = &job.finished {
        // Put the root cause before paths. A rejected transfer is not a completed
        // progress bar, and F5 is only meaningful for a retryable version.
        let (cause, advice) = failure_hint(error, lang);
        let style = Style::default().bg(p.surface);
        let mut lines = vec![
            Line::styled(
                theme::truncate_width(&cause, inner.width as usize),
                style.fg(p.red).add_modifier(Modifier::BOLD),
            ),
            Line::styled(
                theme::truncate_width(advice, inner.width as usize),
                style.fg(p.text),
            ),
        ];
        if inner.height >= 5 {
            lines.push(Line::styled(
                theme::truncate_width(&theme::one_line(error, 400), inner.width as usize),
                style.fg(p.text_dim),
            ));
            lines.push(Line::from(""));
        }
        lines.push(Line::styled(
            if job.retry_target().is_some() {
                lang.pick(
                    "F5 retry   l activity   Esc dismiss",
                    "F5 重试   l 查看活动   Esc 关闭",
                )
            } else {
                lang.pick("l activity   Esc dismiss", "l 查看活动   Esc 关闭")
            },
            style.fg(p.cyan),
        ));
        frame.render_widget(Paragraph::new(lines).style(style), inner);
        return;
    }
    if inner.width < 74 || inner.height < 4 {
        let tip = if let Some(Ok(message)) = &job.finished {
            theme::one_line(message, inner.width as usize)
        } else if job.cancel_requested {
            lang.pick(
                "Waiting for workers · files are being cleaned up",
                "等待线程退出 · 正在清理临时文件",
            )
            .to_string()
        } else {
            format!(
                "{} · {} · {} · {} {}",
                job.batch_source.as_deref().unwrap_or("HTTP"),
                theme::format_speed(job.rate),
                theme::format_bytes(job.total_bytes),
                lang.pick("retries", "重试"),
                job.batch_retries
            )
        };
        let lines = vec![
            Line::from(theme::truncate_width(
                &format!(
                    "{} / {}  {}",
                    job.phase_index,
                    job.phase_total,
                    i18n::localize_job_phase(lang, &job.phase_label)
                ),
                inner.width as usize,
            )),
            Line::from(widgets::progress_spans(
                Some(job.display_ratio),
                inner.width,
                status_color,
                p.cyan,
                t,
                p.surface,
            )),
            Line::from(theme::truncate_width(&tip, inner.width as usize)),
        ];
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().fg(p.text).bg(p.surface)),
            inner,
        );
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(inner);

    // Row 0: phase stepper + source/chunked badges
    let phase_total = job.phase_total.max(1);
    let phase_index = job.phase_index.min(phase_total);
    let mut phase_spans = Vec::new();
    for step in 1..=phase_total.min(6) {
        let active = step == phase_index;
        let done = step < phase_index || job.finished.is_some();
        phase_spans.push(Span::styled(
            if done {
                "● "
            } else if active {
                "◉ "
            } else {
                "○ "
            },
            Style::default()
                .fg(if done {
                    p.green
                } else if active {
                    p.gold
                } else {
                    p.text_faint
                })
                .bg(p.surface),
        ));
    }
    phase_spans.push(Span::styled(
        format!(
            " {}  ·  {}/{}  ·  {}",
            theme::truncate_chars(i18n::localize_job_phase(lang, &job.phase_label), 28),
            phase_index,
            phase_total,
            theme::format_duration(job.elapsed())
        ),
        Style::default().fg(p.text_dim).bg(p.surface),
    ));
    if let Some(src) = job.batch_source.as_deref() {
        phase_spans.push(Span::styled("  ", Style::default().bg(p.surface)));
        phase_spans.push(badge(src.to_ascii_uppercase(), p.cyan, p.surface));
    }
    if job.batch_chunked {
        phase_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
        phase_spans.push(badge(lang.pick("CHUNKED", "分片"), p.purple, p.surface));
    }
    if job.batch_retries > 0 {
        phase_spans.push(Span::styled(
            format!("  ↻{}", job.batch_retries),
            Style::default().fg(p.gold).bg(p.surface),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(phase_spans)).style(Style::default().bg(p.surface)),
        rows[0],
    );

    // Row 1: smooth gradient bar + percentage + ETA
    let ratio = if job.phase_total > 1
        || job.finished.is_some()
        || job.batch_total_bytes > 0
        || job.batch_total_files > 0
    {
        Some(job.display_ratio)
    } else {
        job.latest.as_ref().map(|_| job.display_ratio)
    };
    let eta_text = job
        .remaining_bytes()
        .filter(|_| job.finished.is_none())
        .map(|rem| format!("  ETA {}", theme::format_eta(rem, job.rate)))
        .unwrap_or_default();
    let suffix_len = 7 + eta_text.chars().count();
    let bar_width = inner.width.saturating_sub(suffix_len as u16 + 2).max(8);
    let mut bar_spans = widgets::progress_spans(
        ratio,
        bar_width,
        status_color,
        theme::mix(status_color, p.cyan, 0.45),
        t,
        p.surface,
    );
    if let Some(ratio) = ratio {
        bar_spans.push(Span::styled(
            format!(" {:>3.0}%", ratio * 100.0),
            Style::default()
                .fg(theme::mix(status_color, p.text, 0.25))
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ));
    } else {
        bar_spans.push(Span::styled(
            "  ···",
            Style::default().fg(p.text_dim).bg(p.surface),
        ));
    }
    if !eta_text.is_empty() {
        bar_spans.push(Span::styled(
            eta_text,
            Style::default().fg(p.text_faint).bg(p.surface),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(bar_spans)).style(Style::default().bg(p.surface)),
        rows[1],
    );

    // Row 2: rich telemetry strip (bytes, files, speed, workers, cancel)
    let bytes_text = if job.batch_total_bytes > 0 {
        format!(
            " ↓ {}/{} ",
            theme::format_bytes(job.batch_done_bytes),
            theme::format_bytes(job.batch_total_bytes)
        )
    } else {
        format!(" ↓ {} ", theme::format_bytes(job.total_bytes))
    };
    let files_text = if job.batch_total_files > 0 {
        format!(
            "· {}/{} {} ",
            job.batch_done_files,
            job.batch_total_files,
            lang.pick("files", "个文件")
        )
    } else {
        format!("· {} {} ", job.done_files, lang.pick("files", "个文件"))
    };
    let mut stats = vec![
        Span::styled(bytes_text, Style::default().fg(p.cyan).bg(p.surface)),
        Span::styled(files_text, Style::default().fg(p.text_dim).bg(p.surface)),
    ];
    if job.rate > 512.0 {
        stats.push(Span::styled(
            format!("· {} ", theme::format_speed(job.rate)),
            Style::default()
                .fg(p.green)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ));
    }
    let workers = job.batch_active_workers.max(job.active_files);
    if workers > 0 && job.finished.is_none() {
        stats.push(Span::styled(
            format!("· {workers} {} ", lang.pick("workers", "并发")),
            Style::default().fg(p.text_faint).bg(p.surface),
        ));
    }
    if let Some(latest) = job.current_transfer() {
        if job.batch_total_files == 0 {
            if let Some(total) = latest.total.filter(|total| *total > 0) {
                let percent = if latest.done {
                    100.0
                } else {
                    (latest.bytes as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
                };
                stats.push(Span::styled(
                    format!("· {percent:.0}% "),
                    Style::default()
                        .fg(theme::mix(p.cyan, p.text, 0.2))
                        .bg(p.surface),
                ));
            }
            stats.push(Span::styled(
                format!(
                    "· {}",
                    theme::truncate_chars(&file_label(lang, &latest.label), 24)
                ),
                Style::default().fg(p.text_faint).bg(p.surface),
            ));
        }
    }
    let mut stats_area = rows[2];
    if job.is_running() && !job.cancel_requested {
        // The mouse target must coincide with the visible label, never bytes/rate.
        let text = lang.pick(" [c] cancel ", " [c] 取消 ");
        let width = theme::display_width(text) as u16;
        stats_area.width = stats_area.width.saturating_sub(width);
        let button = Rect::new(stats_area.right(), stats_area.y, width, 1);
        frame.render_widget(
            Paragraph::new(text).style(Style::default().fg(p.gold).bg(p.surface_hi)),
            button,
        );
        register_mouse(button, MouseAction::JobCancel);
    }
    frame.render_widget(
        Paragraph::new(Line::from(stats)).style(Style::default().bg(p.surface)),
        stats_area,
    );

    // Row 3: log tail + throughput sparkline
    if rows[3].height > 0 {
        let message = match &job.finished {
            Some(Ok(message)) => i18n::localize_job_result(lang, message),
            Some(Err(error)) => error.clone(),
            None => job
                .log_tail
                .back()
                .map(|(_, text)| text.clone())
                .unwrap_or_else(|| job.phase_label.clone()),
        };
        let color = match &job.finished {
            Some(Ok(_)) => p.green,
            Some(Err(_)) => p.red,
            None => p.text_dim,
        };
        let show_spark = job.rate_history.len() > 1 && rows[3].width > 36;
        let split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints(if show_spark {
                vec![Constraint::Min(18), Constraint::Length(24)]
            } else {
                vec![Constraint::Min(18)]
            })
            .split(rows[3]);
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                format!(
                    " {}{}",
                    if job.finished.is_some() {
                        lang.pick("esc dismiss  ·  ", "esc 关闭  ·  ")
                    } else {
                        ""
                    },
                    theme::truncate_chars(&message, split[0].width as usize)
                ),
                Style::default().fg(color).bg(p.surface),
            )]))
            .style(Style::default().bg(p.surface)),
            split[0],
        );
        if show_spark {
            let sparkline = Sparkline::default()
                .data(job.rate_history.iter().copied())
                .style(
                    Style::default()
                        .fg(theme::mix(p.green, p.cyan, 0.25))
                        .bg(p.surface),
                );
            frame.render_widget(sparkline, split[1]);
        }
    }
}

fn file_label(lang: i18n::Lang, label: &str) -> String {
    match label {
        "" => lang.pick("download", "下载").into(),
        "Asset" => lang.pick("Asset", "资源").into(),
        "Asset index" => lang.pick("Asset index", "资源索引").into(),
        "Library" => lang.pick("Library", "库").into(),
        other => other.to_string(),
    }
}

fn render_toasts(frame: &mut Frame, app: &App, area: Rect, _t: f64) {
    let p = theme::palette();
    let width = area.width.saturating_sub(4).min(52);
    if width < 24 {
        return;
    }
    let job_height = if app.job.is_some() && app.show_job_panel {
        7
    } else {
        0
    };
    let bottom = area.y + area.height.saturating_sub(2 + job_height);
    for (slot, toast) in app.toasts.iter().rev().take(3).enumerate() {
        let age = toast.born.elapsed().as_secs_f64();
        let ttl = toast.ttl.as_secs_f64();
        let entry = (age / 0.22).clamp(0.0, 1.0);
        let exit = ((age - ttl) / 0.25).clamp(0.0, 1.0);
        let slide = (1.0 - theme::ease_out_back(entry)) * (width as f64 * 0.6);
        let x = (area.x + area.width).saturating_sub(width + 2) as i32 + slide as i32;
        let x = x.clamp(area.x as i32, (area.x + area.width) as i32 - width as i32) as u16;
        let y = bottom.saturating_sub(3 + slot as u16 * 4);
        if y < area.y || y + 3 > area.y + area.height {
            continue;
        }
        let rect = Rect {
            x,
            y,
            width,
            height: 3,
        };
        let (color, icon) = match toast.level {
            LogLevel::Ok => (p.green, "✓"),
            LogLevel::Warn => (p.gold, "!"),
            LogLevel::Error => (p.red, "✕"),
            LogLevel::Debug => (p.text_faint, "·"),
            LogLevel::Info => (p.cyan, "i"),
        };
        let fade = exit * 0.85;
        let color = theme::mix(color, p.bg, fade);
        frame.render_widget(Clear, rect);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(
                Style::default()
                    .fg(theme::mix(color, p.border, 0.35))
                    .bg(p.surface),
            )
            .style(Style::default().bg(p.surface));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let line = Line::from(vec![
            Span::styled(
                format!(" {icon} "),
                Style::default()
                    .fg(color)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                theme::truncate_chars(&toast.text, inner.width.saturating_sub(3) as usize),
                Style::default()
                    .fg(theme::mix(p.text, color, 0.12))
                    .bg(p.surface),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(p.surface)),
            inner,
        );
        register_mouse(rect, MouseAction::Noop);
    }
}

fn render_particles(frame: &mut Frame, app: &App, area: Rect) {
    if app.particles.is_empty() || area.width == 0 || area.height == 0 {
        return;
    }
    let p = theme::palette();
    let buffer: &mut Buffer = frame.buffer_mut();
    for particle in &app.particles {
        let x = area.x as f64 + particle.x * area.width as f64;
        let y = area.y as f64 + particle.y * area.height as f64;
        if x < area.x as f64 || y < area.y as f64 {
            continue;
        }
        let x = x as u16;
        let y = y as u16;
        if x >= area.x + area.width || y >= area.y + area.height {
            continue;
        }
        let ratio = (particle.life / particle.max_life).clamp(0.0, 1.0);
        let color = theme::mix(p.bg, particle.color, ratio);
        if let Some(cell) = buffer.cell_mut((x, y)) {
            cell.set_symbol(&particle.glyph.to_string());
            cell.set_fg(color);
        }
    }
}

fn render_splash(frame: &mut Frame, area: Rect, app: &App) {
    let p = theme::palette();
    frame.render_widget(Block::default().style(Style::default().bg(p.bg)), area);
    let panel_rect = centered_rect(area, 86, 56, 12);
    if panel_rect.width < 24 || panel_rect.height < 9 {
        return;
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme::mix(p.green, p.cyan, 0.45)))
        .style(Style::default().bg(p.surface));
    let inner = block.inner(panel_rect);
    frame.render_widget(block, panel_rect);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Min(0),
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            "◈  HOT-RS-LAUNCHER  ◈",
            Style::default()
                .fg(p.text_dim)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        )]))
        .alignment(Alignment::Center)
        .style(Style::default().bg(p.surface)),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(theme::gradient_text_bg(
            "MINECRAFT",
            p.green,
            p.cyan,
            p.surface,
            app.anim_time() * 1.1,
            true,
        )))
        .alignment(Alignment::Center)
        .style(Style::default().bg(p.surface)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            app.lang().pick(
                "CLI-ONLY · fast, modern, terminal-native",
                "纯终端 · 极速现代 · CLI-ONLY 启动器",
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]))
        .alignment(Alignment::Center)
        .style(Style::default().bg(p.surface)),
        rows[2],
    );

    let total = crate::tui::app::SPLASH_MS as f64 / 1000.0;
    let remaining = app
        .splash_until
        .map(|until| until.saturating_duration_since(std::time::Instant::now()))
        .unwrap_or_default()
        .as_secs_f64();
    let ratio = (1.0 - remaining / total).clamp(0.0, 1.0);
    let bar_width = inner.width.saturating_sub(10).clamp(10, 34);
    let mut spans = widgets::progress_spans(
        Some(ratio),
        bar_width,
        p.green,
        p.cyan,
        app.anim_time(),
        p.surface,
    );
    spans.push(Span::styled(
        format!("  {:>3.0}%", ratio * 100.0),
        Style::default().fg(p.text_dim).bg(p.surface),
    ));
    frame.render_widget(
        Paragraph::new(Line::from(spans))
            .alignment(Alignment::Center)
            .style(Style::default().bg(p.surface)),
        rows[3],
    );
    if rows[4].height > 0 {
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                app.lang()
                    .pick("press any key or click to enter", "按任意键或点击进入"),
                Style::default().fg(p.text_faint).bg(p.surface),
            )]))
            .alignment(Alignment::Center)
            .style(Style::default().bg(p.surface)),
            rows[4],
        );
    }
}

fn render_too_small(frame: &mut Frame, area: Rect, app: &App) {
    let p = theme::palette();
    let lines = vec![
        Line::from(""),
        Line::from(vec![Span::styled(
            "Hot-RS-Launcher",
            Style::default()
                .fg(p.green)
                .bg(p.bg)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(""),
        Line::from(vec![Span::styled(
            app.lang().pick("terminal too small", "终端窗口太小"),
            Style::default()
                .fg(p.gold)
                .bg(p.bg)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(""),
        Line::from(vec![Span::styled(
            format!(
                "{} 52×16 · {} {}×{}",
                app.lang().pick("need at least", "至少需要"),
                app.lang().pick("now", "当前"),
                area.width,
                area.height
            ),
            Style::default().fg(p.text_dim).bg(p.bg),
        )]),
        Line::from(""),
        Line::from(vec![Span::styled(
            format!(
                "{} {}",
                theme::spinner(app.frame),
                if app.job.as_ref().is_some_and(JobView::is_running) {
                    app.lang()
                        .pick("resize · c cancel job", "调整窗口 · c 取消任务")
                } else {
                    app.lang().pick("resize · q exit", "调整窗口 · q 退出")
                }
            ),
            Style::default().fg(p.text_faint).bg(p.bg),
        )]),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .style(Style::default().bg(p.bg)),
        area,
    );
}

pub fn screen_color(screen: Screen) -> Color {
    let p = theme::palette();
    match screen {
        Screen::Dashboard => p.green,
        Screen::Versions => p.cyan,
        Screen::Mods => p.purple,
        Screen::Content => p.orange,
        Screen::Accounts => p.gold,
        Screen::Settings => p.blue,
        Screen::Logs => p.pink,
        Screen::About => p.lime,
        Screen::Tools => p.gold,
    }
}

pub fn level_color(level: LogLevel) -> Color {
    let p = theme::palette();
    match level {
        LogLevel::Info => p.cyan,
        LogLevel::Ok => p.green,
        LogLevel::Warn => p.gold,
        LogLevel::Error => p.red,
        LogLevel::Debug => p.text_faint,
    }
}

pub fn level_icon(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Info => "·",
        LogLevel::Ok => "✓",
        LogLevel::Warn => "!",
        LogLevel::Error => "✕",
        LogLevel::Debug => "·",
    }
}

fn utc_clock() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!(
        "{:02}:{:02} UTC",
        (seconds / 3600) % 24,
        (seconds / 60) % 60
    )
}

pub fn log_line(log: &LogLine, width: u16) -> Line<'static> {
    let p = theme::palette();
    let mins = log.at.as_secs() / 60;
    let secs = log.at.as_secs() % 60;
    let color = level_color(log.level);
    let text_width = width.saturating_sub(13) as usize;
    Line::from(vec![
        Span::styled(
            format!("{mins:02}:{secs:02} "),
            Style::default().fg(p.text_faint).bg(p.surface),
        ),
        Span::styled(
            format!("{} ", level_icon(log.level)),
            Style::default().fg(color).bg(p.surface),
        ),
        Span::styled(
            theme::truncate_width(&log.text, text_width),
            Style::default()
                .fg(if log.level == LogLevel::Debug {
                    p.text_faint
                } else {
                    p.text_dim
                })
                .bg(p.surface),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discover::DiscoverKind;
    use crate::progress::TransferEvent;
    use crate::tui::app::{
        Bootstrap, ConfirmAction, ContentKind, JobView, Modal, MouseAction, PickerItem, PickerKind,
        PickerState, Screen, SearchFocus, SearchState,
    };
    use crate::tui::input::TextInput;
    use crate::tui::jobs::LogLevel;
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::time::{Duration, Instant};

    fn app_with_data() -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("minecraft");
        let version = game.join("versions").join("1.21.4");
        std::fs::create_dir_all(version.join("mods")).unwrap();
        std::fs::write(
            version.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"net.minecraft.client.main.Main","libraries":[],"downloads":{"client":{"url":"https://example.org/client.jar"}}}"#,
        )
        .unwrap();
        std::fs::write(version.join("1.21.4.jar"), vec![0u8; 2048]).unwrap();
        std::fs::write(version.join("mods/sodium.jar"), vec![0u8; 1536]).unwrap();
        std::fs::write(version.join("mods/lithium.jar.disabled"), vec![0u8; 700]).unwrap();
        std::fs::create_dir_all(version.join("saves").join("World One")).unwrap();
        std::fs::write(
            version.join("saves").join("World One").join("level.dat"),
            b"fixture",
        )
        .unwrap();
        std::fs::write(
            version.join("saves").join("World One").join("icon.png"),
            b"png",
        )
        .unwrap();
        std::fs::create_dir_all(version.join("resourcepacks")).unwrap();
        {
            use std::io::Write;
            let file =
                std::fs::File::create(version.join("resourcepacks").join("Pack.zip")).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("pack.mcmeta", zip::write::FileOptions::default())
                .unwrap();
            zip.write_all(br#"{"pack":{"pack_format":15,"description":"Test pack"}}"#)
                .unwrap();
            zip.finish().unwrap();
        }
        std::fs::create_dir_all(version.join("shaderpacks")).unwrap();
        {
            use std::io::Write;
            let file =
                std::fs::File::create(version.join("shaderpacks").join("TestShader.zip")).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file(
                "shaders/shaders.properties",
                zip::write::FileOptions::default(),
            )
            .unwrap();
            zip.write_all(b"profile.MEDIUM=\n").unwrap();
            zip.finish().unwrap();
        }
        std::fs::write(
            version.join("options.txt"),
            b"renderDistance:12\nresourcePacks:[\"file/Pack.zip\",\"vanilla\"]\nshaderPack:TestShader.zip\n",
        )
        .unwrap();
        let fabric_profile = game
            .join("libraries")
            .join("fabric")
            .join("fabric-profile-1.21.4.json");
        std::fs::create_dir_all(fabric_profile.parent().unwrap()).ok();
        std::fs::write(fabric_profile, b"{}").ok();
        crate::account::AccountManager::set_offline_metadata(&game, "Steve").unwrap();
        let launcher = crate::launcher::MinecraftLauncher::new(&game, 2).unwrap();
        let (tx, _rx) = crate::tui::jobs::channel();
        let mut app = App::new(
            launcher,
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        app.settings.active_version = Some("1.21.4".into());
        app.refresh_local();
        for (level, text) in [
            (LogLevel::Info, "Version 1.21.4 detected"),
            (LogLevel::Ok, "Fabric profile ready"),
            (LogLevel::Warn, "A mod is disabled"),
            (LogLevel::Error, "Example error entry"),
            (LogLevel::Debug, "internal detail"),
        ] {
            app.add_log(level, text);
        }
        app.toast(LogLevel::Ok, "Ready to play");
        (app, dir)
    }

    fn dump_terminal(terminal: &Terminal<TestBackend>) -> String {
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer.cell((x, y)).map(|cell| cell.symbol()).unwrap_or(" "));
            }
            out.push('\n');
        }
        out
    }

    fn render_at(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        dump_terminal(&terminal)
    }

    #[test]
    fn microsoft_settings_wrap_navigation_mask_and_cancel_at_minimum_size() {
        use crate::auth::client::Client;
        use crate::tui::app::{AppCommand, InputAction};
        let (mut app, _tmp) = app_with_data();
        let before = std::fs::read(app.game_dir.join("launcher_accounts.json")).unwrap();
        app.settings.language = "zh".into();
        app.screen = Screen::Accounts;
        app.modal = Some(Modal::ClientSetup {
            client: Client::resolve(&app.game_dir, None, None),
            scroll: 0,
        });
        let key = |code| KeyEvent::new(code, KeyModifiers::empty());
        let compact = |t: String| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        let first = compact(render_at(&mut app, 52, 16));
        assert!(
            first.contains("尚未设置应用程序") && first.contains("https://entra.microsoft.com/"),
            "{first}"
        );
        assert_eq!(app.handle_key(key(KeyCode::End)), AppCommand::None);
        let last = compact(render_at(&mut app, 52, 16));
        assert!(
            last.contains("set-gxMC_LAUNCHER_CLIENT_ID") && last.contains("docs/MICROSOFT.md"),
            "{last}"
        );
        assert_eq!(app.handle_key(key(KeyCode::Enter)), AppCommand::None);
        assert!(matches!(
            app.modal,
            Some(Modal::Input {
                action: InputAction::MicrosoftClient,
                ..
            })
        ));
        app.handle_paste("private-error");
        assert_eq!(app.handle_key(key(KeyCode::Enter)), AppCommand::None);
        let invalid = compact(render_at(&mut app, 52, 16));
        assert!(
            invalid.contains("UUID格式错误") && !invalid.contains("private-error"),
            "{invalid}"
        );
        app.handle_key(key(KeyCode::Esc));
        assert!(app.modal.is_none());
        assert!(!app.game_dir.join(crate::auth::client::FILE).exists());
        assert_eq!(
            std::fs::read(app.game_dir.join("launcher_accounts.json")).unwrap(),
            before
        );
    }

    #[test]
    fn about_screen_shows_author_and_both_repositories() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::About;
        let text = render_at(&mut app, 110, 34);
        assert!(text.contains("Hotsteel2901"), "{text}");
        assert!(
            text.contains("github.com/Hotsteel2901/mc_rs_cli_launcher"),
            "{text}"
        );
        assert!(
            text.contains("codeberg.org/hotsteel/mc_rs_cli_launcher"),
            "{text}"
        );
        assert!(text.contains("GPL-3.0-only"), "{text}");
        assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
    }

    #[test]
    fn renders_every_screen_at_common_sizes() {
        let (mut app, _dir) = app_with_data();
        assert_eq!(app.versions.len(), 1);
        assert_eq!(app.mods.len(), 2);
        assert_eq!(app.accounts.len(), 1);
        for (width, height) in [(120, 40), (100, 32), (80, 24), (60, 20), (52, 16)] {
            for screen in Screen::ALL {
                app.screen = screen;
                let text = render_at(&mut app, width, height);
                assert!(!text.trim().is_empty());
            }
        }
        app.screen = Screen::Dashboard;
        let tiny = render_at(&mut app, 40, 12);
        assert!(tiny.contains("too small"));
    }

    #[test]
    fn renders_java_picker_settings_rows_and_update_badges() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Settings;
        app.settings_cursor = 7;
        let text = render_at(&mut app, 120, 40);
        assert!(text.contains("JVM arguments"), "{text}");
        assert!(text.contains("Garbage collector"), "{text}");
        assert!(
            text.contains("PROFILE PREVIEW") || text.contains("JVM"),
            "{text}"
        );

        app.settings_cursor = 6;
        app.settings_activate();
        let text = render_at(&mut app, 120, 40);
        assert!(text.contains("Auto-detect"), "{text}");
        assert!(
            text.contains("Java runtime") || text.contains("Java"),
            "{text}"
        );
        app.modal = None;

        app.mod_updates = vec![crate::update::ModUpdate {
            file: app.game_dir.join("versions/1.21.4/mods/sodium.jar"),
            filename: "sodium-2.jar".into(),
            enabled: true,
            project: "Sodium".into(),
            current: "0.5.0".into(),
            latest: "0.6.0".into(),
            download_url: "https://example.invalid/sodium.jar".into(),
            download_name: "sodium-2.jar".into(),
            download_sha1: None,
        }];
        app.refresh_mods();
        app.screen = Screen::Mods;
        for (width, height) in [(120, 40), (80, 24), (60, 20)] {
            let text = render_at(&mut app, width, height);
            assert!(text.contains("↑"), "{width}x{height}: {text}");
        }

        app.screen = Screen::Dashboard;
        let text = render_at(&mut app, 120, 40);
        assert!(
            text.contains("press u") || text.contains("可更新"),
            "{text}"
        );
    }

    #[test]
    fn discover_overlay_defaults_to_browse_and_shows_loader_badges() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.search = SearchState::default();
        app.search.open = true;
        app.search.kind = DiscoverKind::Shaders;
        app.search.browse = true;
        app.search.total_hits = 1;
        app.search.results = crate::tui::app::parse_search_hits(&serde_json::json!({
            "hits": [{
                "slug": "bsl-shaders",
                "title": "BSL Shaders",
                "description": "Bright and colorful",
                "author": "CaptTatsu",
                "downloads": 42,
                "categories": ["iris", "optifine"],
                "project_type": "shader"
            }]
        }));
        app.search.list_state.select(Some(0));
        let text = render_at(&mut app, 110, 34);
        assert!(text.contains("BROWSE"), "{text}");
        assert!(text.contains("BSL Shaders"), "{text}");
        assert!(
            text.contains("Iris + OptiFine") || text.contains("shader loaders"),
            "{text}"
        );
    }

    #[test]
    fn discover_marks_installed_mods_and_optimization_category() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.search = SearchState::default();
        app.search.open = true;
        app.search.kind = DiscoverKind::Mods;
        app.search.category = Some("optimization".into());
        app.search.total_hits = 2;
        app.search.results = crate::tui::app::parse_search_hits(&serde_json::json!({
            "hits": [
                {
                    "slug": "sodium", "title": "Sodium", "description": "Fast",
                    "author": "jellysquid3", "downloads": 10,
                    "categories": ["fabric", "optimization"], "project_type": "mod",
                    "_installed": true, "_installed_version": "0.6.0"
                },
                {
                    "slug": "lithium", "title": "Lithium", "description": "Fast logic",
                    "author": "jellysquid3", "downloads": 9,
                    "categories": ["fabric", "optimization"], "project_type": "mod"
                }
            ]
        }));
        app.search.list_state.select(Some(0));
        let text = render_at(&mut app, 110, 34);
        assert!(text.contains("Sodium"), "{text}");
        assert!(
            text.contains("installed") || text.contains("已安装"),
            "{text}"
        );
        assert!(
            text.contains("category optimization") || text.contains("分类 optimization"),
            "{text}"
        );
    }

    #[test]
    fn discover_pages_categories_and_browse_reset() {
        let (mut app, _dir) = app_with_data();
        app.search = SearchState::default();
        app.search.open = true;
        app.search.kind = DiscoverKind::Mods;
        app.search.focus = SearchFocus::Results;
        app.search.results = crate::tui::app::parse_search_hits(&serde_json::json!({
            "hits": [{
                "slug": "sodium", "title": "Sodium", "description": "Fast",
                "author": "jellysquid3", "downloads": 10,
                "categories": ["fabric", "optimization"], "project_type": "mod"
            }]
        }));
        app.search.list_state.select(Some(0));

        let _ = app.handle_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE));
        assert_eq!(app.search.page, 1);
        app.search.focus = SearchFocus::Results;
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('['), KeyModifiers::NONE));
        assert_eq!(app.search.page, 0);

        app.search.focus = SearchFocus::Results;
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        assert_eq!(app.search.category.as_deref(), Some("optimization"));
        app.search.focus = SearchFocus::Results;
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        assert!(app.search.category.is_none());

        app.search.input.set("sodium");
        app.search.browse = false;
        app.search.focus = SearchFocus::Results;
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        assert!(app.search.input.value().is_empty());
        assert!(app.search.browse);
    }

    #[test]
    fn mods_optimization_shortcut_opens_confirmation() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Mods;
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('O'), KeyModifiers::SHIFT));
        assert!(matches!(
            app.modal,
            Some(Modal::Confirm {
                action: ConfirmAction::InstallOptimizations,
                ..
            })
        ));
    }

    #[test]
    fn settings_cursor_reaches_every_row() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Settings;
        app.settings_cursor = 0;
        for _ in 0..20 {
            let _ = app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        assert_eq!(app.settings_cursor, crate::tui::app::SETTINGS_ROWS - 1);
    }

    #[test]
    fn content_screen_toggles_packs_and_deletes_worlds() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Content;
        assert_eq!(app.content_kind, ContentKind::Saves);
        assert_eq!(app.saves.len(), 1);
        assert_eq!(app.saves[0].folder, "World One");
        assert!(app.saves[0].has_icon);

        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert_eq!(app.content_kind, ContentKind::ResourcePacks);
        assert_eq!(app.resourcepacks.len(), 1);
        assert!(app.resourcepacks[0].enabled);

        let _ = app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert!(!app.resourcepacks[0].enabled);
        let options =
            std::fs::read_to_string(app.game_dir.join("versions/1.21.4/options.txt")).unwrap();
        assert!(!options.contains("file/Pack.zip"));
        assert!(options.contains("renderDistance:12"));

        let _ = app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert!(app.resourcepacks[0].enabled);

        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert_eq!(app.content_kind, ContentKind::Shaders);
        assert_eq!(app.shaders.len(), 1);
        assert!(app.shaders[0].enabled);
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert!(!app.shaders[0].enabled);
        let options =
            std::fs::read_to_string(app.game_dir.join("versions/1.21.4/options.txt")).unwrap();
        assert!(options.contains("shaderPack:OFF"));
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert!(app.shaders[0].enabled);

        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert_eq!(app.content_kind, ContentKind::Saves);
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert!(matches!(
            app.modal,
            Some(Modal::Confirm {
                action: ConfirmAction::DeleteSave(_),
                ..
            })
        ));
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(app.saves.is_empty());
        assert!(!app
            .game_dir
            .join("versions/1.21.4/saves/World One")
            .exists());
    }

    #[test]
    fn renders_content_screen_with_saves_and_packs() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Content;
        let text = render_at(&mut app, 110, 34);
        assert!(text.contains("World One"), "{text}");
        assert!(text.contains("SAVES") || text.contains("存档"), "{text}");

        app.content_kind = ContentKind::ResourcePacks;
        let text = render_at(&mut app, 110, 34);
        assert!(text.contains("Pack.zip"), "{text}");
        assert!(
            text.contains("ENABLED") || text.contains("已启用"),
            "{text}"
        );
        let text = render_at(&mut app, 80, 24);
        assert!(text.contains("Pack.zip"), "{text}");
        app.content_kind = ContentKind::Shaders;
        let text = render_at(&mut app, 110, 34);
        assert!(text.contains("TestShader.zip"), "{text}");
        let text = render_at(&mut app, 60, 20);
        assert!(!text.trim().is_empty(), "{text}");
    }

    #[test]
    fn mouse_switches_content_tabs() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Content;
        let (x, y, action) = find_action(&mut app, 110, 34, |action| {
            matches!(action, MouseAction::ContentTab(1))
        })
        .expect("content tab hitbox");
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        assert_eq!(app.content_kind, ContentKind::ResourcePacks);
        let (x, y, action) = find_action(&mut app, 110, 34, |action| {
            matches!(action, MouseAction::ContentTab(0))
        })
        .expect("content tab hitbox");
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        assert_eq!(app.content_kind, ContentKind::Saves);
    }

    #[test]
    fn renders_overlays_jobs_splash_and_effects() {
        let (mut app, _dir) = app_with_data();
        app.screen = Screen::Mods;

        let mut job = JobView::new(1, "Download Minecraft 1.24");
        job.on_phase(3, 4, "Downloading assets".into());
        for (index, bytes) in [128u64, 512, 900].into_iter().enumerate() {
            job.on_transfer(TransferEvent {
                id: format!("asset-{index}"),
                label: "Asset".into(),
                bytes,
                total: Some(1024),
                done: index == 2,
            });
        }
        app.job = Some(job);
        let running = render_at(&mut app, 100, 30);
        assert!(running.contains("RUNNING"));
        if let Some(job) = app.job.as_mut() {
            job.finished = Some(Ok("done".into()));
            job.finished_at = Some(Instant::now());
        }
        let complete = render_at(&mut app, 100, 30);
        assert!(complete.contains("COMPLETE"));
        if let Some(job) = app.job.as_mut() {
            job.finished = Some(Err("network failed".into()));
            job.finished_at = Some(Instant::now());
        }
        let failed = render_at(&mut app, 100, 30);
        assert!(failed.contains("FAILED"));
        app.job = None;

        app.search.open = true;
        app.search.focus = SearchFocus::Results;
        app.search.results = crate::tui::app::parse_search_hits(&serde_json::json!({
            "hits": [{"slug":"sodium","title":"Sodium","description":"Fast renderer","author":"jelly","downloads":4200000,"categories":["fabric","optimization"]}]
        }));
        app.search.list_state.select(Some(0));
        assert!(render_at(&mut app, 100, 30).contains("Sodium"));
        app.search.open = false;

        app.modal = Some(Modal::Help { scroll: 0 });
        assert!(render_at(&mut app, 100, 30).contains("GLOBAL"));
        app.modal = Some(Modal::Confirm {
            title: "Uninstall mod".into(),
            lines: vec!["Remove sodium.jar?".into()],
            action: crate::tui::app::ConfirmAction::Quit,
            danger: true,
        });
        assert!(render_at(&mut app, 100, 30).contains("confirm"));
        app.modal = Some(Modal::Input {
            title: "Add offline account".into(),
            hint: "letters only".into(),
            input: TextInput::new("St"),
            action: crate::tui::app::InputAction::OfflineName,
            error: Some("Name too short".into()),
        });
        assert!(render_at(&mut app, 100, 30).contains("Name too short"));
        app.modal = Some(Modal::Picker(PickerState::new(
            "Download Minecraft",
            "enter select",
            PickerKind::RemoteVersions,
            vec![
                PickerItem {
                    id: "1.21.4".into(),
                    label: "1.21.4".into(),
                    meta: "release · 2024-12-03".into(),
                    tag: "release".into(),
                    installed: true,
                },
                PickerItem {
                    id: "24w01a".into(),
                    label: "24w01a".into(),
                    meta: "snapshot · 2024-01-03".into(),
                    tag: "snapshot".into(),
                    installed: false,
                },
            ],
        )));
        assert!(render_at(&mut app, 100, 30).contains("1.21.4"));
        if let Some(Modal::Picker(picker)) = app.modal.as_mut() {
            picker.loading = true;
            picker.items.clear();
            picker.filtered.clear();
        }
        let _ = render_at(&mut app, 100, 30);
        if let Some(Modal::Picker(picker)) = app.modal.as_mut() {
            picker.loading = false;
            picker.error = Some("offline".into());
        }
        assert!(render_at(&mut app, 100, 30).contains("offline"));
        app.modal = Some(Modal::Login { selected: 0 });
        assert!(render_at(&mut app, 100, 30).contains("Device code"));

        app.modal = None;
        app.splash_until = Some(Instant::now() + Duration::from_millis(1200));
        assert!(render_at(&mut app, 100, 30).contains("MINECRAFT"));
        app.splash_until = None;

        app.particles.push(crate::tui::app::Particle {
            x: 0.5,
            y: 0.5,
            vx: 0.0,
            vy: 0.0,
            life: 1.0,
            max_life: 1.0,
            glyph: '✦',
            color: theme::palette().gold,
        });
        assert!(render_at(&mut app, 100, 30).contains('✦'));
    }

    fn find_action(
        app: &mut App,
        width: u16,
        height: u16,
        predicate: impl Fn(MouseAction) -> bool,
    ) -> Option<(u16, u16, MouseAction)> {
        let _ = render_at(app, width, height);
        for y in 0..height {
            for x in 0..width {
                if let Some(action) = mouse_action_at(x, y) {
                    if predicate(action) {
                        return Some((x, y, action));
                    }
                }
            }
        }
        None
    }

    fn left_click(x: u16, y: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::empty(),
        }
    }

    #[test]
    fn language_setting_switches_chinese_and_back() {
        let (mut app, _dir) = app_with_data();
        app.screen = Screen::Settings;
        let (x, y, action) = find_action(&mut app, 100, 30, |action| {
            matches!(action, MouseAction::SettingsIncrease(0))
        })
        .expect("language value hitbox");
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        assert_eq!(app.settings.language, "zh");
        let chinese = render_at(&mut app, 100, 30);
        let compact: String = chinese.chars().filter(|ch| !ch.is_whitespace()).collect();
        assert!(compact.contains("偏好设置"), "{chinese}");
        assert!(compact.contains("界面语言"), "{chinese}");

        let (x, y, action) = find_action(&mut app, 100, 30, |action| {
            matches!(action, MouseAction::SettingsDecrease(0))
        })
        .expect("language value hitbox");
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        assert_eq!(app.settings.language, "en");
        let english = render_at(&mut app, 100, 30);
        assert!(english.contains("PREFERENCES"), "{english}");

        app.screen = Screen::Settings;
        app.settings_cursor = 0;
        let _ = app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::empty()));
        assert_eq!(app.settings.language, "zh");
        let _ = app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::empty()));
        assert_eq!(app.settings.language, "en");
    }

    #[test]
    fn chinese_mode_localizes_all_main_screens_and_modals() {
        let (mut app, _dir) = app_with_data();
        app.settings.language = "zh".into();
        app.toasts.clear();
        let compact =
            |text: &str| -> String { text.chars().filter(|ch| !ch.is_whitespace()).collect() };
        for (screen, expected) in [
            (Screen::Versions, "版本详情"),
            (Screen::Mods, "模组详情"),
            (Screen::Content, "内容详情"),
            (Screen::Accounts, "账号详情"),
            (Screen::Logs, "活动"),
            (Screen::Settings, "偏好设置"),
            (Screen::About, "关于"),
        ] {
            app.screen = screen;
            app.modal = None;
            let text = compact(&render_at(&mut app, 110, 34));
            assert!(text.contains(expected), "missing {expected}: {text}");
        }

        app.screen = Screen::About;
        let text = compact(&render_at(&mut app, 110, 34));
        assert!(text.contains("两个托管平台上的仓库同名"), "{text}");
        assert!(text.contains("与Mojang/Microsoft无隶属关系"), "{text}");

        app.screen = Screen::Mods;
        app.search.open = true;
        app.search.results = crate::tui::app::parse_search_hits(&serde_json::json!({
            "hits": [{"slug":"sodium","title":"Sodium","description":"Fast renderer","author":"jelly","downloads":42,"categories":["fabric"]}]
        }));
        let text = compact(&render_at(&mut app, 110, 34));
        assert!(text.contains("结果"), "{text}");
        assert!(text.contains("作者"), "{text}");
        app.search.open = false;

        app.modal = Some(Modal::Help { scroll: 0 });
        let text = compact(&render_at(&mut app, 110, 34));
        assert!(text.contains("帮助"), "{text}");
        assert!(text.contains("全局"), "{text}");

        app.modal = Some(Modal::Login { selected: 0 });
        let text = compact(&render_at(&mut app, 110, 34));
        assert!(text.contains("Microsoft登录"), "{text}");
        assert!(text.contains("浏览器"), "{text}");
        app.modal = None;
    }

    #[test]
    fn mouse_can_navigate_click_rows_and_handle_modals() {
        let (mut app, _dir) = app_with_data();
        app.screen = Screen::Dashboard;
        let (x, y, action) = find_action(&mut app, 100, 30, |action| {
            matches!(action, MouseAction::Nav(Screen::Versions))
        })
        .expect("versions nav hitbox");
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        assert_eq!(app.screen, Screen::Versions);

        app.screen = Screen::Mods;
        let (x, y, action) = find_action(&mut app, 100, 30, |action| {
            matches!(action, MouseAction::ModsRow(1))
        })
        .expect("mod row hitbox");
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        assert_eq!(app.mod_sel, 1);

        app.modal = Some(Modal::Confirm {
            title: "Clear activity".into(),
            lines: vec!["Clear all entries?".into()],
            action: ConfirmAction::ClearLogs,
            danger: false,
        });
        let (x, y, action) = find_action(&mut app, 100, 30, |action| {
            matches!(action, MouseAction::ConfirmNo)
        })
        .expect("confirm no hitbox");
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        assert!(app.modal.is_none());

        app.modal = Some(Modal::Picker(PickerState::new(
            "Download Minecraft",
            "enter select",
            PickerKind::RemoteVersions,
            vec![
                PickerItem {
                    id: "1.21.4".into(),
                    label: "1.21.4".into(),
                    meta: "release".into(),
                    tag: "release".into(),
                    installed: true,
                },
                PickerItem {
                    id: "1.21.3".into(),
                    label: "1.21.3".into(),
                    meta: "release".into(),
                    tag: "release".into(),
                    installed: false,
                },
            ],
        )));
        let (x, y, action) = find_action(&mut app, 100, 30, |action| {
            matches!(action, MouseAction::PickerRow(1))
        })
        .expect("picker row hitbox");
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        match app.modal.as_ref() {
            Some(Modal::Picker(picker)) => assert_eq!(picker.selected, 1),
            _ => panic!("picker modal missing"),
        }
        let _ = app.handle_mouse(left_click(x, y), Some(action));
        assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
    }

    #[test]
    fn mouse_click_skips_the_splash() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = Some(Instant::now() + Duration::from_secs(30));
        assert!(app.splash_active());
        let _ = app.handle_mouse(left_click(1, 1), None);
        assert!(!app.splash_active());
    }

    #[test]
    fn mouse_wheel_moves_settings_cursor() {
        let (mut app, _dir) = app_with_data();
        app.screen = Screen::Settings;
        let _ = render_at(&mut app, 100, 30);
        let scroll = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::empty(),
        };
        let _ = app.handle_mouse(scroll, None);
        assert_eq!(app.settings_cursor, 1);
        let scroll = MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::empty(),
        };
        let _ = app.handle_mouse(scroll, None);
        assert_eq!(app.settings_cursor, 0);
    }

    #[test]
    fn compact_tabs_keep_all_destinations_and_explicit_focus_in_both_languages() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.toasts.clear();
        for language in ["zh", "en"] {
            app.settings.language = language.into();
            for screen in Screen::ALL {
                app.screen = screen;
                let text = render_at(&mut app, 52, 16);
                let nav = text.lines().nth(2).unwrap();
                // TestBackend stores a trailing blank cell after each double-
                // column glyph. Compare that physical representation exactly.
                let title = screen
                    .title(app.lang())
                    .chars()
                    .map(|c| {
                        let glyph = c.to_string();
                        let w = theme::display_width(&glyph);
                        format!("{glyph}{}", " ".repeat(w.saturating_sub(1)))
                    })
                    .collect::<String>();
                assert!(
                    nav.contains(&format!("[{} {title}]", screen.shortcut())),
                    "{text}"
                );
                for dest in Screen::ALL {
                    assert!((0..52).any(
                        |x| matches!(mouse_action_at(x,2),Some(MouseAction::Nav(d)) if d==dest)
                    ));
                }
            }
        }
    }

    #[test]
    fn dashboard_marks_busy_and_does_not_offer_a_second_launch() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.toasts.clear();
        app.java_probing = false;
        app.java_major = Some(17);
        app.versions[0].java_major = Some(21);
        let s = render_at(&mut app, 52, 16);
        assert!(s.contains("Java needs 21 · found 17"), "{s}");
        app.job = Some(JobView::new(81, "Downloading"));
        app.show_job_panel = false;
        let s = render_at(&mut app, 96, 28);
        assert!(
            s.contains("TASK ACTIVE") && !s.contains("LAUNCH GAME"),
            "{s}"
        );
        assert!(!MOUSE_HITBOXES.with(|h| h
            .borrow()
            .iter()
            .any(|b| matches!(b.action, MouseAction::DashboardPrimary))));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.show_job_panel);
        app.toasts.clear();
        let job = app.job.as_mut().unwrap();
        job.retry_version = Some("1.21.4".into());
        assert!(job.retry_target().is_none());
        job.finished = Some(Err(format!("{} HTTP 403", "long/path/".repeat(22))));
        assert_eq!(job.retry_target(), Some("1.21.4"));
        let s = render_at(&mut app, 52, 16);
        assert!(
            s.contains("HTTP 403") && s.contains("F5") && s.contains("permission"),
            "{s}"
        );
        app.job.as_mut().unwrap().finished = Some(Ok("done".into()));
        assert!(app.job.as_ref().unwrap().retry_target().is_none());
    }

    #[test]
    fn filtering_help_and_update_hint_have_real_keyboard_targets() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.toasts.clear();
        let press = |app: &mut App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        press(&mut app, KeyCode::Char('u'));
        assert_eq!(app.screen, Screen::Mods);
        press(&mut app, KeyCode::Char('f'));
        assert!(render_at(&mut app, 52, 16).contains("keep"));
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::F(1));
        press(&mut app, KeyCode::End);
        let bottom = render_at(&mut app, 52, 16);
        press(&mut app, KeyCode::Up);
        let prev = render_at(&mut app, 52, 16);
        assert_ne!(bottom, prev);
        press(&mut app, KeyCode::Home);
        assert!(render_at(&mut app, 52, 16).contains("HELP"));
        press(&mut app, KeyCode::F(1));
        assert!(app.modal.is_none());
    }

    #[test]
    fn renders_empty_workspace_and_onboarding() {
        let dir = tempfile::tempdir().unwrap();
        let launcher = crate::launcher::MinecraftLauncher::new(dir.path(), 2).unwrap();
        let (tx, _rx) = crate::tui::jobs::channel();
        let mut app = App::new(
            launcher,
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        let dashboard = render_at(&mut app, 100, 30);
        assert!(dashboard.contains("No instance yet"), "{dashboard}");
        assert!(dashboard.contains("No account"), "{dashboard}");
        for screen in Screen::ALL {
            app.screen = screen;
            let _ = render_at(&mut app, 80, 24);
        }
    }

    #[test]
    fn survives_extreme_content_and_minimum_sizes() {
        let (mut app, _dir) = app_with_data();
        let long = "A".repeat(400);
        if let Some(row) = app.mods.first_mut() {
            row.display = format!("{long}.jar");
            row.file = format!("{long}.jar");
        }
        if let Some(account) = app.accounts.first_mut() {
            account.username = "VeryLongFallbackName".into();
            account.uuid = "0123456789abcdef0123456789abcdef".into();
        }
        app.logs.push(LogLine {
            at: Duration::from_secs(9),
            level: LogLevel::Error,
            text: long.repeat(20),
        });
        app.toast(LogLevel::Warn, long.repeat(5));
        app.search.open = true;
        app.search.focus = SearchFocus::Results;
        app.search.input.set(long.clone());
        app.search.kind = crate::discover::DiscoverKind::Shaders;
        app.search.total_hits = u64::MAX;
        app.search.results = vec![crate::tui::app::SearchHit {
            title: long.clone(),
            slug: "extremely-long-slug".into(),
            description: long.repeat(4),
            author: long.clone(),
            downloads: u64::MAX,
            categories: long.repeat(3),
            loaders: vec!["iris".into(), "optifine".into()],
            installed: false,
            installed_version: None,
        }];
        app.search.list_state.select(Some(0));

        let mut job = JobView::new(9, long.repeat(3));
        job.on_phase(3, 4, long.repeat(2));
        job.on_transfer(TransferEvent {
            id: "x".into(),
            label: long.repeat(2),
            bytes: u64::MAX,
            total: Some(u64::MAX),
            done: false,
        });
        app.job = Some(job);

        for (width, height) in [(52, 16), (60, 20), (80, 24)] {
            for screen in Screen::ALL {
                app.search.open = screen == Screen::Mods;
                app.screen = screen;
                let _ = render_at(&mut app, width, height);
            }
        }
        app.search.open = false;

        app.modal = Some(Modal::Confirm {
            title: long.clone(),
            lines: vec![long.repeat(4); 20],
            action: crate::tui::app::ConfirmAction::Quit,
            danger: true,
        });
        let _ = render_at(&mut app, 52, 16);
        app.modal = Some(Modal::Input {
            title: long.clone(),
            hint: long.repeat(3),
            input: TextInput::new(long.repeat(2)),
            action: crate::tui::app::InputAction::JavaPath,
            error: Some(long.repeat(4)),
        });
        let _ = render_at(&mut app, 52, 16);
        let items = (0..500)
            .map(|index| PickerItem {
                id: format!("item-{index}"),
                label: long.clone(),
                meta: long.repeat(2),
                tag: "snapshot".into(),
                installed: index % 2 == 0,
            })
            .collect();
        let mut picker = PickerState::new(
            long.clone(),
            long.repeat(2),
            PickerKind::RemoteVersions,
            items,
        );
        picker.selected = 499;
        picker.list_state.select(Some(499));
        app.modal = Some(Modal::Picker(picker));
        let _ = render_at(&mut app, 52, 16);
        app.modal = Some(Modal::Login { selected: 1 });
        let _ = render_at(&mut app, 52, 16);
        app.modal = Some(Modal::Help { scroll: usize::MAX });
        let _ = render_at(&mut app, 52, 16);
        app.modal = None;
        app.splash_until = Some(Instant::now() + Duration::from_millis(500));
        let _ = render_at(&mut app, 52, 16);
        app.splash_until = None;
        let _ = render_at(&mut app, 20, 5);
    }

    #[ignore]
    #[test]
    fn preview_dashboard_for_manual_review() {
        let (mut app, _dir) = app_with_data();
        app.toasts.clear();
        app.screen = Screen::Dashboard;
        println!("=== DASHBOARD ===\n{}", render_at(&mut app, 110, 34));
        app.screen = Screen::Versions;
        println!("=== VERSIONS ===\n{}", render_at(&mut app, 110, 34));
        app.screen = Screen::Mods;
        println!("=== MODS ===\n{}", render_at(&mut app, 110, 34));
        app.screen = Screen::Accounts;
        println!("=== ACCOUNTS ===\n{}", render_at(&mut app, 110, 34));
        app.screen = Screen::Settings;
        println!("=== SETTINGS ===\n{}", render_at(&mut app, 110, 34));
        app.screen = Screen::Logs;
        println!("=== LOGS ===\n{}", render_at(&mut app, 110, 34));
        app.screen = Screen::About;
        println!("=== ABOUT ===\n{}", render_at(&mut app, 110, 34));
        app.screen = Screen::Mods;
        app.search.open = true;
        app.search.focus = SearchFocus::Input;
        app.search.input.set("sodium");
        app.search.results = crate::tui::app::parse_search_hits(&serde_json::json!({
            "hits": [
                {"slug":"sodium","title":"Sodium","description":"Modern rendering engine that greatly improves performance","author":"jelly","downloads":4200000,"categories":["fabric","optimization"]},
                {"slug":"sodium-extra","title":"Sodium Extra","description":"Features that shouldn't be in Sodium","author":"FlashyReese","downloads":2000000,"categories":["fabric"]}
            ]
        }));
        app.search.list_state.select(Some(0));
        println!("=== SEARCH ===\n{}", render_at(&mut app, 110, 34));
        app.search.open = false;
        app.modal = Some(Modal::Picker(PickerState::new(
            "Download Minecraft",
            "Type to filter · enter select · r refresh · esc close",
            PickerKind::RemoteVersions,
            vec![
                PickerItem {
                    id: "1.21.4".into(),
                    label: "1.21.4".into(),
                    meta: "release · 2024-12-03".into(),
                    tag: "release".into(),
                    installed: true,
                },
                PickerItem {
                    id: "1.21.3".into(),
                    label: "1.21.3".into(),
                    meta: "release · 2024-10-23".into(),
                    tag: "release".into(),
                    installed: false,
                },
                PickerItem {
                    id: "24w45a".into(),
                    label: "24w45a".into(),
                    meta: "snapshot · 2024-11-06".into(),
                    tag: "snapshot".into(),
                    installed: false,
                },
            ],
        )));
        println!("=== PICKER ===\n{}", render_at(&mut app, 110, 34));
        app.modal = Some(Modal::Help { scroll: 0 });
        println!("=== HELP ===\n{}", render_at(&mut app, 110, 34));
        app.modal = None;
        app.screen = Screen::Dashboard;
        println!("=== 80x24 ===\n{}", render_at(&mut app, 80, 24));
        println!("=== 60x20 ===\n{}", render_at(&mut app, 60, 20));
        app.toasts.clear();
        app.java_probing = false;
        app.java_major = Some(21);
        app.java_path = Some("/usr/lib/jvm/java-21/bin/java".into());
        app.screen = Screen::Dashboard;
        println!("=== CLEAN 100x30 ===\n{}", render_at(&mut app, 100, 30));

        app.settings.language = "zh".into();
        app.toasts.clear();
        for (name, screen) in [
            ("DASHBOARD", Screen::Dashboard),
            ("VERSIONS", Screen::Versions),
            ("MODS", Screen::Mods),
            ("ACCOUNTS", Screen::Accounts),
            ("SETTINGS", Screen::Settings),
            ("LOGS", Screen::Logs),
        ] {
            app.screen = screen;
            println!("=== ZH {name} ===\n{}", render_at(&mut app, 110, 34));
        }
        app.screen = Screen::Mods;
        app.search.open = true;
        app.search.focus = SearchFocus::Input;
        app.search.input.set("sodium");
        app.search.results = crate::tui::app::parse_search_hits(&serde_json::json!({
            "hits": [
                {"slug":"sodium","title":"Sodium","description":"Modern rendering engine that greatly improves performance","author":"jelly","downloads":4200000,"categories":["fabric","optimization"]}
            ]
        }));
        app.search.list_state.select(Some(0));
        println!("=== ZH SEARCH ===\n{}", render_at(&mut app, 110, 34));
        app.search.open = false;
        app.modal = Some(Modal::Help { scroll: 0 });
        println!("=== ZH HELP ===\n{}", render_at(&mut app, 110, 34));
        app.modal = Some(Modal::Confirm {
            title: "卸载模组".into(),
            lines: vec!["从当前版本移除 sodium.jar？".into()],
            action: ConfirmAction::ClearLogs,
            danger: true,
        });
        println!("=== ZH CONFIRM ===\n{}", render_at(&mut app, 110, 34));
        app.modal = None;
        app.settings.language = "en".into();

        for screen in [
            Screen::Versions,
            Screen::Mods,
            Screen::Accounts,
            Screen::Settings,
        ] {
            app.screen = screen;
            println!(
                "=== {:?} 80x24 ===\n{}",
                screen,
                render_at(&mut app, 80, 24)
            );
        }

        let mut job = JobView::new(42, "Download Minecraft 1.21.4");
        job.on_phase(3, 4, "Libraries and natives".into());
        for index in 0..8 {
            job.on_transfer(TransferEvent {
                id: format!("asset-{index}"),
                label: if index % 2 == 0 {
                    "Library".into()
                } else {
                    "Asset".into()
                },
                bytes: 512 * 1024 * (index + 1) as u64,
                total: Some(8 * 1024 * 1024),
                done: index == 7,
            });
        }
        job.tick(0.5);
        job.tick(0.5);
        app.job = Some(job);
        app.screen = Screen::Dashboard;
        println!("=== JOB 110x32 ===\n{}", render_at(&mut app, 110, 32));
        app.job = None;

        app.modal = Some(Modal::Confirm {
            title: "Uninstall mod".into(),
            lines: vec![
                "Remove sodium.jar from the active version?".into(),
                "The jar file is deleted from disk.".into(),
            ],
            action: crate::tui::app::ConfirmAction::Quit,
            danger: true,
        });
        println!("=== CONFIRM ===\n{}", render_at(&mut app, 90, 26));
        app.modal = Some(Modal::Login { selected: 1 });
        println!("=== LOGIN ===\n{}", render_at(&mut app, 90, 26));
        app.modal = Some(Modal::Input {
            title: "Add offline account".into(),
            hint: "1–16 letters, digits or underscores · enter save · esc cancel".into(),
            input: TextInput::new("Steve"),
            action: crate::tui::app::InputAction::OfflineName,
            error: None,
        });
        println!("=== INPUT ===\n{}", render_at(&mut app, 80, 24));
        app.modal = None;
        app.screen = Screen::Mods;
        app.search.open = true;
        app.search.focus = SearchFocus::Results;
        app.search.input.set("sodium");
        app.search.results = crate::tui::app::parse_search_hits(&serde_json::json!({
            "hits": [
                {"slug":"sodium","title":"Sodium","description":"Modern rendering engine that greatly improves performance","author":"jelly","downloads":4200000,"categories":["fabric","optimization"]},
                {"slug":"sodium-extra","title":"Sodium Extra","description":"Features that shouldn't be in Sodium","author":"FlashyReese","downloads":2000000,"categories":["fabric"]}
            ]
        }));
        app.search.list_state.select(Some(0));
        assert_eq!(app.search.input.value(), "sodium");
        let search_text = render_at(&mut app, 80, 24);
        assert!(
            search_text.contains("sodium"),
            "search input lost: {search_text}"
        );
        println!("=== SEARCH 80x24 ===\n{search_text}");
        app.search.open = false;
        app.screen = Screen::Dashboard;
        app.toast(LogLevel::Warn, "A background task was cancelled safely.");
        println!("=== TOAST ===\n{}", render_at(&mut app, 90, 26));
    }

    #[test]
    fn renders_all_themes_and_ux_modes_cleanly() {
        use crate::tui::config::UxMode;
        use crate::tui::theme::ThemeId;
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        for theme_id in ThemeId::ALL {
            app.settings.theme = theme_id.code().into();
            for mode in UxMode::ALL {
                app.settings.ux_mode = mode.code().into();
                app.screen = Screen::Dashboard;
                let text = render_at(&mut app, 118, 34);
                assert!(!text.trim().is_empty());
                if mode == UxMode::Guided {
                    assert!(text.contains("CHECKLIST"), "{text}");
                } else if mode == UxMode::Expert {
                    assert!(text.contains("LIVE CLI EQUIVALENT"), "{text}");
                }
            }
        }
        // Reset global theme back to default for sibling tests.
        theme::set_theme(ThemeId::Emerald);
    }

    #[test]
    fn command_palette_filters_and_executes_actions() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Dashboard;

        // Open via Ctrl+P
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert!(matches!(app.modal, Some(Modal::CommandPalette(_))));
        let rendered = render_at(&mut app, 110, 34);
        assert!(rendered.contains("COMMAND PALETTE"), "{rendered}");

        // Filter for "theme" and execute
        for ch in "theme".chars() {
            let _ = app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        let before_theme = app.settings.theme.clone();
        let _ = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.modal.is_none());
        assert_ne!(app.settings.theme, before_theme);

        // Open via `:` and jump to Tools
        let _ = app.handle_key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE));
        for ch in "nav-tools".chars() {
            let _ = app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        let _ = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.screen, Screen::Tools);
        theme::set_theme(theme::ThemeId::Emerald);
    }

    #[test]
    fn tools_screen_renders_doctor_speedtest_prune_and_diagnosis() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Tools;

        app.doctor_report = Some(crate::maintenance::doctor(&app.game_dir));
        app.tools_cursor = 0;
        let doc_text = render_at(&mut app, 110, 34);
        assert!(doc_text.contains("DOCTOR"), "{doc_text}");
        assert!(doc_text.contains("Platform"), "{doc_text}");

        app.speedtest_results = vec![
            crate::http::MirrorBenchmark {
                id: "official".into(),
                name: "Mojang Official".into(),
                url: "https://launchermeta.mojang.com".into(),
                latency_ms: Some(140),
                bytes: 512_000,
                speed_bps: 3_500_000.0,
                error: None,
            },
            crate::http::MirrorBenchmark {
                id: "bmcl".into(),
                name: "BMCLAPI Mirror".into(),
                url: "https://bmclapi2.bangbang93.com".into(),
                latency_ms: Some(42),
                bytes: 512_000,
                speed_bps: 12_000_000.0,
                error: None,
            },
        ];
        app.speedtest_recommended = Some("bmcl".into());
        app.tools_cursor = 1;
        let st_text = render_at(&mut app, 110, 34);
        assert!(st_text.contains("BMCLAPI"), "{st_text}");
        assert!(st_text.contains("RECOMMENDED: bmcl"), "{st_text}");

        app.prune_plan = Some(crate::maintenance::PrunePlan {
            libraries: vec![app.game_dir.join("libraries/a.jar")],
            assets: Vec::new(),
            bytes: 4096,
            unreadable: Vec::new(),
        });
        app.tools_cursor = 4;
        let prune_text = render_at(&mut app, 110, 34);
        assert!(prune_text.contains("4.0 KiB"), "{prune_text}");

        app.last_diagnosis = Some(crate::diagnose::Diagnosis {
            source: "crash-2026.txt".into(),
            findings: vec![crate::diagnose::Finding {
                severity: crate::diagnose::Severity::Error,
                title: "内存不足".into(),
                title_en: "Out of memory".into(),
                detail: "OOM".into(),
                hint: "增加内存".into(),
                hint_en: "Raise --ram".into(),
            }],
            excerpt: Vec::new(),
        });
        app.tools_cursor = 5;
        let diag_text = render_at(&mut app, 110, 34);
        assert!(diag_text.contains("Out of memory"), "{diag_text}");

        app.settings.language = "zh".into();
        let zh_diag = render_at(&mut app, 110, 34);
        let compact: String = zh_diag.chars().filter(|ch| !ch.is_whitespace()).collect();
        assert!(compact.contains("内存不足"), "{zh_diag}");
    }

    #[test]
    fn job_panel_renders_batch_telemetry_eta_and_chunked_badge() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Dashboard;
        let mut job = JobView::new(77, "Download Minecraft 1.21.4");
        job.on_phase(3, 4, "Libraries and natives".into());
        job.on_batch(crate::progress::BatchEvent {
            label: "Libraries".into(),
            done_files: 40,
            total_files: 80,
            done_bytes: 20 * 1024 * 1024,
            total_bytes: 40 * 1024 * 1024,
            active_workers: 12,
            source: "BMCLAPI".into(),
            chunked: true,
            retries: 2,
        });
        job.rate = 5.0 * 1024.0 * 1024.0;
        let ratio = job.target_ratio().expect("blended phase+batch ratio");
        assert!(
            ratio > 0.6 && ratio < 0.66,
            "expected blended ratio ~0.625, got {ratio}"
        );
        job.display_ratio = ratio;
        app.job = Some(job);
        let text = render_at(&mut app, 118, 34);
        assert!(text.contains("BMCLAPI"), "{text}");
        assert!(text.contains("CHUNKED"), "{text}");
        assert!(text.contains("40/80"), "{text}");
        assert!(text.contains("ETA"), "{text}");
    }

    #[test]
    fn drag_and_drop_paste_opens_import_preview_and_renders_every_size() {
        let (mut app, dir) = app_with_data();
        app.splash_until = None;
        // Build a CurseForge-style traditional .zip modpack, a mod jar and a
        // resource pack, then "drop" all three in one bracketed paste.
        let drops = dir.path().join("drops dir");
        std::fs::create_dir_all(&drops).unwrap();
        let make_zip = |path: &std::path::Path, entries: &[(&str, &[u8])]| {
            use std::io::Write;
            let file = std::fs::File::create(path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            for (name, bytes) in entries {
                zip.start_file(*name, zip::write::FileOptions::default())
                    .unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        };
        let pack = drops.join("BMC Test Pack.zip");
        make_zip(
            &pack,
            &[
                (
                    "manifest.json",
                    br#"{"manifestType":"minecraftModpack","name":"BMC Test","minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.4.20","primary":true}],"recommendedRam":10112},"files":[{"projectID":1,"fileID":2}],"overrides":"overrides"}"#,
                ),
                ("overrides/config/a.toml", b"x=1"),
            ],
        );
        let jar = drops.join("cool-mod.jar");
        make_zip(
            &jar,
            &[("fabric.mod.json", br#"{"id":"coolmod","name":"Cool Mod"}"#)],
        );
        let rp = drops.join("pretty.zip");
        make_zip(
            &rp,
            &[(
                "pack.mcmeta",
                br#"{"pack":{"pack_format":15,"description":"Pretty"}}"#,
            )],
        );

        // GNOME/KDE terminals quote paths with spaces; macOS/Konsole escape spaces;
        // Wayland/URI drops percent-encode spaces in file:// URIs.
        let escaped_jar = jar.display().to_string().replace(' ', "\\ ");
        let uri_rp = url::Url::from_file_path(&rp).unwrap();
        let pasted = format!("'{}' {} {}\n", pack.display(), escaped_jar, uri_rp);
        app.handle_paste(&pasted);
        let Some(Modal::DropImport(state)) = app.modal.as_ref() else {
            panic!("drop did not open the import preview");
        };
        assert_eq!(state.assets.len(), 3);
        assert!(state.has_modpack());
        assert!(
            state.install_loader,
            "loader auto-install defaults on for modpacks"
        );
        assert_eq!(state.target_instance.as_deref(), Some("1.21.4"));

        for (w, h) in [(120, 40), (100, 32), (80, 24), (60, 20)] {
            let text = render_at(&mut app, w, h);
            assert!(!text.trim().is_empty());
        }
        let text = render_at(&mut app, 120, 40);
        assert!(text.contains("DROP IMPORT"), "{text}");
        assert!(text.contains("CURSEFORGE"), "{text}");
        assert!(text.contains("MC 1.20.1"), "{text}");
        assert!(text.contains("forge 47.4.20"), "{text}");
        assert!(text.contains("MOD"), "{text}");
        assert!(text.contains("RESOURCE PACK"), "{text}");
        assert!(text.contains("1.21.4"), "{text}");

        // Keyboard toggles and navigation stay inside the modal.
        app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        let Some(Modal::DropImport(state)) = app.modal.as_ref() else {
            panic!("modal closed unexpectedly");
        };
        assert!(!state.install_loader);
        assert_eq!(state.selected, 1);

        // Chinese rendering of the same modal.
        app.settings.language = "zh".into();
        let zh: String = render_at(&mut app, 120, 40)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(zh.contains("拖放导入资产"), "{zh}");

        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.modal.is_none());

        // Pasting non-paths outside any modal must not open anything.
        app.handle_paste("just some text");
        assert!(app.modal.is_none());

        // A dropped quoted path inside a path input is unwrapped to a clean path.
        app.open_import_modpack_input();
        app.handle_paste(&format!("'{}'", pack.display()));
        let Some(Modal::Input { input, .. }) = app.modal.as_ref() else {
            panic!("input modal missing");
        };
        assert_eq!(input.value(), pack.display().to_string());
    }

    #[test]
    fn login_modal_descriptions_and_narrow_about_screen_are_not_clipped() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;

        // Login modal must show full descriptions for both Browser and Device code.
        app.modal = Some(Modal::Login { selected: 0 });
        let login_text = render_at(&mut app, 100, 30);
        assert!(
            login_text.contains("Opens your default browser"),
            "Browser description clipped: {login_text}"
        );
        assert!(
            login_text.contains("verification URL") || login_text.contains("验证网址"),
            "Device code description clipped: {login_text}"
        );
        app.modal = None;

        // About screen must keep both repo URLs on narrow terminals instead of dropping lines.
        app.screen = Screen::About;
        let narrow_about = render_at(&mut app, 60, 22);
        assert!(narrow_about.contains("github.com"), "{narrow_about}");
        assert!(narrow_about.contains("codeberg.org"), "{narrow_about}");
    }

    #[test]
    fn new_tools_views_and_narrow_stacked_layouts_render_in_en_and_zh() {
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.screen = Screen::Tools;

        // Tool 8: Server Ping & Bookmarks
        app.server_pings = vec![crate::servers::ServerPingEntry {
            name: "测试生存服".into(),
            address: "127.0.0.1:25565".into(),
            source: "launcher".into(),
            status: Some(crate::ping::ServerStatus {
                host: "127.0.0.1".into(),
                port: 25565,
                version_name: "Paper 1.21.4".into(),
                protocol: 769,
                players_online: 12,
                players_max: 100,
                motd: "Welcome!".into(),
                latency_ms: 24,
                sample_players: Vec::new(),
            }),
            error: None,
        }];
        app.tools_cursor = 8;
        let srv_en = render_at(&mut app, 110, 32);
        assert!(srv_en.contains("24ms"), "{srv_en}");
        assert!(srv_en.contains("12/100"), "{srv_en}");

        // Tool 9: Game Log Viewer
        app.game_log = Some(crate::diagnose::InstanceLogSnapshot {
            path: app.game_dir.join("versions/1.21.4/logs/latest.log"),
            total_lines: 3,
            lines: vec![
                "[12:00:00] [main/INFO]: Starting Minecraft".into(),
                "[12:00:01] [main/WARN]: Low memory".into(),
                "[12:00:02] [main/ERROR]: Failed to load mixin".into(),
            ],
            error_count: 1,
            warn_count: 1,
        });
        app.tools_cursor = 9;
        let log_en = render_at(&mut app, 110, 32);
        assert!(log_en.contains("Failed to load mixin"), "{log_en}");
        assert!(log_en.contains("1E/1W"), "{log_en}");

        // Tool 10: Disk Usage & Playtime
        app.disk_stats = Some(crate::maintenance::DiskStats {
            total_bytes: 500 * 1024 * 1024,
            versions_bytes: 300 * 1024 * 1024,
            assets_bytes: 150 * 1024 * 1024,
            libraries_bytes: 50 * 1024 * 1024,
            total_play_time_secs: 3720,
            total_launches: 7,
            total_mods: 2,
            instances: vec![crate::maintenance::InstanceStatRow {
                id: "1.21.4".into(),
                base: "1.21.4".into(),
                loaders: vec!["fabric".into()],
                total_bytes: 300 * 1024 * 1024,
                saves_bytes: 20 * 1024 * 1024,
                mods_enabled: 2,
                mods_disabled: 0,
                play_time_secs: 3720,
                launch_count: 7,
            }],
            ..Default::default()
        });
        app.tools_cursor = 10;
        let stats_en = render_at(&mut app, 110, 32);
        assert!(stats_en.contains("500.0 MiB"), "{stats_en}");
        assert!(stats_en.contains("TOP INSTANCES"), "{stats_en}");

        // Chinese rendering & narrow stacked layout (60x20, 52x16) across master-detail screens.
        app.settings.language = "zh".into();
        let stats_zh: String = render_at(&mut app, 110, 32)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(stats_zh.contains("占用最高的实例"), "{stats_zh}");

        for screen in [
            Screen::Versions,
            Screen::Mods,
            Screen::Content,
            Screen::Accounts,
            Screen::Tools,
            Screen::Logs,
        ] {
            app.screen = screen;
            for (w, h) in [(60, 20), (52, 16)] {
                let text = render_at(&mut app, w, h);
                assert!(!text.trim().is_empty(), "{screen:?} at {w}x{h} empty");
            }
        }
    }

    #[test]
    fn resource_search_tabs_and_detail_page_render_in_en_and_zh_at_all_sizes() {
        use std::collections::HashMap;
        let (mut app, _dir) = app_with_data();
        app.splash_until = None;
        app.search.open = true;
        app.search.kind = crate::discover::DiscoverKind::Mods;
        app.search.focus = SearchFocus::Results;
        app.search.results = vec![crate::tui::app::SearchHit {
            slug: "sodium".into(),
            title: "Sodium".into(),
            author: "jellysquid3".into(),
            description: "Modern rendering engine for Minecraft".into(),
            downloads: 12_500_000,
            categories: "optimization".into(),
            loaders: vec!["fabric".into()],
            installed: false,
            installed_version: None,
        }];

        // 1. Discover search overlay renders all 5 resource tabs & registers mouse hitboxes.
        let search_en = render_at(&mut app, 120, 36);
        assert!(search_en.contains("Mods"), "{search_en}");
        assert!(search_en.contains("Resource packs"), "{search_en}");
        assert!(search_en.contains("Shaders"), "{search_en}");
        assert!(search_en.contains("Data packs"), "{search_en}");
        assert!(search_en.contains("Modpacks"), "{search_en}");
        for tab_idx in 0..5 {
            assert!(
                find_action(&mut app, 120, 36, |a| {
                    matches!(a, MouseAction::SearchKindTab(i) if i == tab_idx)
                })
                .is_some(),
                "missing SearchKindTab({tab_idx})"
            );
        }

        // 2. Populate ProjectDetail and open the HMCL/PCL2-style detail page.
        let project = serde_json::json!({
            "id": "AANobbMI",
            "slug": "sodium",
            "project_type": "mod",
            "title": "Sodium",
            "description": "Fast rendering engine with high FPS",
            "downloads": 12_500_000,
            "followers": 88_000,
            "license": { "id": "LGPL-3.0" },
            "client_side": "required",
            "server_side": "unsupported"
        });
        let versions = vec![
            serde_json::json!({
                "id": "v-rec",
                "name": "Sodium 0.6.0",
                "version_number": "0.6.0+mc1.21.4",
                "version_type": "release",
                "date_published": "2025-02-20T10:00:00Z",
                "downloads": 250_000,
                "game_versions": ["1.21.4", "1.21.3"],
                "loaders": ["fabric", "quilt"],
                "files": [{ "filename": "sodium-0.6.0.jar", "size": 1_048_576, "primary": true }],
                "dependencies": [
                    { "project_id": "P7dR8mSH", "dependency_type": "required" },
                    { "project_id": "mOgUt4GM", "dependency_type": "optional" }
                ],
                "changelog": "- Faster chunk rebuilds\n- Reduced frame spikes"
            }),
            serde_json::json!({
                "id": "v-old",
                "name": "Sodium 0.5.8",
                "version_number": "0.5.8+mc1.20.4",
                "version_type": "release",
                "date_published": "2024-06-01T10:00:00Z",
                "downloads": 900_000,
                "game_versions": ["1.20.4"],
                "loaders": ["fabric"],
                "files": [{ "filename": "sodium-0.5.8.jar", "size": 850_000, "primary": true }],
                "dependencies": []
            }),
        ];
        let mut dep_meta = HashMap::new();
        dep_meta.insert(
            "P7dR8mSH".into(),
            serde_json::json!({ "id": "P7dR8mSH", "slug": "fabric-api", "title": "Fabric API" }),
        );
        dep_meta.insert(
            "mOgUt4GM".into(),
            serde_json::json!({ "id": "mOgUt4GM", "slug": "modmenu", "title": "Mod Menu" }),
        );
        let installed = HashMap::new();
        let detail = crate::discover::build_project_detail(
            &project,
            &versions,
            &dep_meta,
            &installed,
            Some("1.21.4"),
            Some("fabric"),
            crate::content::ShaderLoaderStatus::default(),
        );
        app.search.detail.open = true;
        app.search.detail.slug = "sodium".into();
        app.search.detail.title = "Sodium".into();
        app.search.detail.compatible_only = false;
        app.search.detail.detail = Some(detail);
        app.search.detail.select_recommended_if_visible();

        let en = render_at(&mut app, 120, 40);
        assert!(en.contains("Sodium"), "{en}");
        assert!(en.contains("0.6.0+mc1.21.4"), "{en}");
        assert!(en.contains("★"), "{en}");
        assert!(en.contains("Fabric API"), "{en}");
        assert!(en.contains("fabric"), "{en}");
        assert!(en.contains("1.21.4"), "{en}");

        // Verify clickable detail hitboxes exist.
        assert!(find_action(&mut app, 120, 40, |a| matches!(a, MouseAction::DetailBack)).is_some());
        assert!(find_action(&mut app, 120, 40, |a| matches!(
            a,
            MouseAction::DetailFilterMc
        ))
        .is_some());
        assert!(find_action(&mut app, 120, 40, |a| matches!(
            a,
            MouseAction::DetailFilterLoader
        ))
        .is_some());
        assert!(find_action(&mut app, 120, 40, |a| matches!(
            a,
            MouseAction::DetailVersionRow(0)
        ))
        .is_some());
        assert!(find_action(&mut app, 120, 40, |a| matches!(
            a,
            MouseAction::DetailInspectDep(0)
        ))
        .is_some());
        assert!(find_action(&mut app, 120, 40, |a| matches!(
            a,
            MouseAction::DetailInstallSelected
        ))
        .is_some());
        assert!(find_action(&mut app, 120, 40, |a| matches!(
            a,
            MouseAction::DetailInstallRecommended
        ))
        .is_some());

        // Chinese localization & responsive narrow/tiny sizes.
        app.settings.language = "zh".into();
        let zh: String = render_at(&mut app, 120, 40)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(zh.contains("资源详情"), "{zh}");
        assert!(zh.contains("智能推荐"), "{zh}");
        assert!(zh.contains("依赖列表"), "{zh}");
        assert!(zh.contains("FabricAPI"), "{zh}");

        for (w, h) in [(80, 24), (60, 20), (52, 16)] {
            let text = render_at(&mut app, w, h);
            assert!(!text.trim().is_empty(), "detail page empty at {w}x{h}");
        }
    }
}
