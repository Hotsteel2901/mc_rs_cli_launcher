//! Individual TUI screens: UX-mode-adaptive dashboard, versions, mods, content,
//! accounts, settings, activity logs, about, tools & maintenance, and Modrinth discover.

use std::path::Path;
use std::time::Duration;

use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

use crate::content::{game_mode_label, ShaderSupport};
use crate::discover::{DiscoverKind, MatchLevel};
use crate::tui::app::{
    App, ContentKind, MouseAction, QuickAction, Screen, SearchFocus, TOOLS_COUNT,
};
use crate::tui::config::UxMode;
use crate::tui::i18n::Lang;
use crate::tui::theme;
use crate::tui::ui::log_line;
use crate::tui::ui::register_mouse;
use crate::tui::ui::widgets::{
    badge, empty_state, input_line, meter_spans, mini_panel, panel, scroll_tag, soft_badge,
    solid_badge, split_master_detail,
};

pub fn render_screen(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    match app.screen {
        Screen::Dashboard => dashboard(frame, app, area, t),
        Screen::Versions => versions(frame, app, area, t),
        Screen::Mods => mods(frame, app, area, t),
        Screen::Content => content(frame, app, area, t),
        Screen::Accounts => accounts(frame, app, area, t),
        Screen::Settings => settings(frame, app, area, t),
        Screen::Logs => logs(frame, app, area, t),
        Screen::About => about(frame, app, area, t),
        Screen::Tools => tools(frame, app, area, t),
    }
}

// ── dashboard ─────────────────────────────────────────────────────

fn dashboard(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    // The library stays visible alongside launch details on spacious terminals.
    let area = if area.width >= 84 && area.height >= 15 && app.versions.len() > 1 {
        let [library, _, main] = Layout::horizontal([
            Constraint::Length((area.width / 3).min(34)),
            Constraint::Length(1),
            Constraint::Min(54),
        ])
        .areas(area);
        instance_library(frame, app, library, t);
        main
    } else {
        area
    };
    let mode = app.ux_mode();
    if area.height <= 10 {
        hero(frame, app, area, t);
        return;
    }
    let hero_height = if area.height >= 26 {
        9
    } else if area.height >= 20 {
        8
    } else {
        7
    };
    // All four onboarding actions need six rows including the border. Don't
    // silently drop "Launch" at the common 72x22 and 80x24 sizes.
    let guided = mode == UxMode::Guided;
    let show_middle = area.height >= if guided { 17 } else { 18 };
    let middle_height = match mode {
        UxMode::Guided => 6,
        UxMode::Standard => {
            if area.height >= 24 {
                5
            } else {
                3
            }
        }
        UxMode::Expert => {
            if area.height >= 26 {
                8
            } else {
                5
            }
        }
    };

    let gap = u16::from(!guided || area.height >= 19);
    let mut constraints = vec![Constraint::Length(hero_height), Constraint::Length(gap)];
    if show_middle {
        constraints.push(Constraint::Length(middle_height));
        constraints.push(Constraint::Length(gap));
    }
    constraints.push(Constraint::Min(4));
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let mut index = 0;
    hero(frame, app, rows[index], t);
    index += 2;
    if show_middle {
        match mode {
            UxMode::Guided => guided_checklist(frame, app, rows[index], t),
            UxMode::Standard => stats(frame, app, rows[index], t),
            UxMode::Expert => expert_middle(frame, app, rows[index], t),
        }
        index += 2;
    }

    let bottom = rows[index];
    if bottom.width >= 73 && bottom.height >= 6 {
        let split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(65),
                Constraint::Length(1),
                Constraint::Percentage(34),
            ])
            .split(bottom);
        activity(frame, app, split[0], t);
        quick_actions(frame, app, split[2], t);
    } else {
        activity(frame, app, bottom, t);
    }
}

fn instance_library(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let active = app
        .versions
        .iter()
        .position(|row| Some(&row.id) == app.settings.active_version.as_ref())
        .unwrap_or(0);
    let title = format!(
        "{}   {}/{}",
        lang.pick("LIBRARY", "实例库"),
        active + 1,
        app.versions.len()
    );
    let block = panel(title, p.cyan, false, t, p.surface_alt);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let count = (inner.height as usize - 2) / 3;
    let start = active
        .saturating_sub(count / 2)
        .min(app.versions.len().saturating_sub(count));
    for (slot, (idx, v)) in app
        .versions
        .iter()
        .enumerate()
        .skip(start)
        .take(count)
        .enumerate()
    {
        let selected = idx == active;
        let bg = if selected {
            theme::mix(p.surface, p.green, 0.16)
        } else {
            p.surface_alt
        };
        let style = Style::default().bg(bg).fg(p.text_dim);
        let row = Rect::new(inner.x, inner.y + slot as u16 * 3, inner.width, 3);
        let loader = v
            .loaders
            .first()
            .map(String::as_str)
            .unwrap_or(lang.pick("Vanilla", "原版"));
        let detail = format!(
            "  {loader} · {} {}",
            v.mods_enabled,
            lang.pick("mods", "模组")
        );
        let time = theme::format_playtime(v.play_time_secs, lang == Lang::Chinese);
        let lines = vec![
            Line::styled(
                format!(
                    "{} {}",
                    if selected { "▌" } else { " " },
                    theme::truncate_width(&v.id, inner.width as usize - 3)
                ),
                style
                    .fg(if selected { p.green } else { p.text })
                    .add_modifier(Modifier::BOLD),
            ),
            Line::styled(theme::truncate_width(&detail, inner.width as usize), style),
            Line::styled(
                format!("  {}×  ·  {time}", v.launch_count),
                style.fg(p.text_faint),
            ),
        ];
        frame.render_widget(Paragraph::new(lines).style(style), row);
        register_mouse(row, MouseAction::ActivateInstance(idx));
    }
    let bottom = Rect::new(inner.x, inner.bottom() - 2, inner.width, 2);
    frame.render_widget(
        Paragraph::new(lang.pick(
            " ↑↓ Switch   2 Manage\n + n  Download",
            " ↑↓ 切换   2 管理实例\n + n  下载版本",
        ))
        .style(Style::default().fg(p.cyan).bg(p.surface)),
        bottom,
    );
    register_mouse(
        Rect::new(bottom.x, bottom.y, bottom.width, 1),
        MouseAction::Nav(Screen::Versions),
    );
    register_mouse(
        Rect::new(bottom.x, bottom.y + 1, bottom.width, 1),
        MouseAction::QuickAction(QuickAction::Download),
    );
}
fn hero(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        format!(
            "{} · {}",
            lang.pick("LAUNCH DECK  ↑↓", "启动台  ↑↓"),
            app.ux_mode().label(lang)
        ),
        p.green,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 30 {
        return;
    }
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(60),
            Constraint::Length(1),
            Constraint::Min(20),
        ])
        .split(inner);
    let left = columns[0];
    let right = columns[2];

    let width = left.width as usize;
    let current = app.current_version();
    let job = app.job.as_ref().filter(|job| job.is_running());
    let account = app.current_account();
    let text = Style::default().fg(p.text).bg(p.surface);
    let strong = text.add_modifier(Modifier::BOLD);
    let line = |msg: &str, color| Line::styled(theme::truncate_width(msg, width), text.fg(color));
    let mut lines = Vec::new();
    if let Some(row) = current {
        let loader = app
            .active_loader()
            .unwrap_or_else(|| lang.pick("Vanilla", "原版").into());
        let label = theme::truncate_width(&loader, 12);
        let prefix = if width >= 38 { "Minecraft " } else { "" };
        let title = format!("{prefix}{}", row.id);
        let remaining = width.saturating_sub(theme::display_width(&label) + 6);
        lines.push(Line::from(vec![
            Span::styled("▶ ", strong.fg(p.green)),
            Span::styled(theme::truncate_width(&title, remaining), strong),
            Span::styled("  ", text),
            badge(label, p.purple, p.surface),
        ]));
        let required = row.java_major.map_or_else(|| "?".into(), |v| v.to_string());
        let host = if app.java_probing {
            "…".to_owned()
        } else {
            app.java_major
                .map_or_else(|| lang.pick("none", "无").into(), |v| v.to_string())
        };
        let mismatch = matches!((row.java_major,app.java_major),(Some(a),Some(b)) if a>b)
            || (!app.java_probing && app.java_major.is_none());
        let java = if lang == Lang::Chinese {
            format!("  Java 需要 {required} · 检测 {host}")
        } else {
            format!("  Java needs {required} · found {host}")
        };
        lines.push(line(&java, if mismatch { p.gold } else { p.text_dim }));
        if left.height >= 5 {
            let mut meta = vec![format!(
                "{} {}",
                row.mods_enabled,
                lang.pick("mods", "个模组")
            )];
            if row.has_overrides {
                meta.push(lang.pick("custom", "独立配置").to_string())
            }
            if let Some(server) = row.server.as_deref() {
                meta.push(format!("@{server}"));
            }
            if row.launch_count > 0 {
                meta.push(format!(
                    "{} · {}×",
                    theme::format_playtime(row.play_time_secs, lang == Lang::Chinese),
                    row.launch_count
                ));
            }
            lines.push(line(&format!("  {}", meta.join(" · ")), p.text_dim));
        }
    } else if app.versions.is_empty() {
        lines.push(Line::styled(
            lang.pick("◈ No instance yet.", "◈ 还没有游戏实例。"),
            strong.fg(p.gold),
        ));
        lines.push(line(
            lang.pick(
                "  Enter: install · 2 → I: import",
                "  回车下载 · 2 → I 导入",
            ),
            p.text_dim,
        ));
    } else {
        lines.push(Line::styled(
            lang.pick("◈ Choose an instance", "◈ 请选择当前实例"),
            strong.fg(p.gold),
        ));
        lines.push(line(
            lang.pick("  2 → ↑↓ → v to activate", "  2 → ↑↓ → v 设为当前"),
            p.text_dim,
        ));
    }
    if left.height >= 6 {
        lines.push(Line::from(""))
    }
    if let Some(account) = account {
        let kind = account_kind_label(lang, &account.kind);
        let color = match account.kind.as_str() {
            "msa" => p.cyan,
            "yggdrasil" => p.purple,
            _ => p.gold,
        };
        let limit = width.saturating_sub(theme::display_width(kind) + 6);
        lines.push(Line::from(vec![
            Span::styled("◉ ", strong.fg(color)),
            Span::styled(theme::truncate_width(&account.username, limit), strong),
            Span::styled("  ", text),
            soft_badge(kind, color, p.surface_alt),
        ]));
        let expiry = app.account_expiry_label(account);
        let note = if account.kind == "offline" {
            lang.pick("Offline · 5 to switch", "离线身份 · 5 切换账号")
        } else if expiry.is_empty() {
            lang.pick("5 to review account", "5 查看账号状态")
        } else {
            &expiry
        };
        if lines.len() < left.height as usize {
            lines.push(line(&format!("  {note}"), p.text_dim));
        }
    } else {
        lines.push(Line::styled(
            lang.pick("◌ No account · 5 to add", "◌ 没有账号 · 按 5 添加"),
            strong.fg(p.gold),
        ));
        if lines.len() < left.height as usize {
            lines.push(line(
                lang.pick("  m Microsoft · a offline", "  m 微软 · a 离线 · y 外置"),
                p.text_dim,
            ))
        }
    }
    if lines.len() < left.height as usize {
        let (next, color) = if let Some(job) = job {
            (
                if job.cancel_requested {
                    lang.pick("Cancelling · please wait", "正在取消 · 请稍候")
                } else {
                    lang.pick("j task panel · c cancel", "j 任务面板 · c 取消")
                },
                p.gold,
            )
        } else if app.versions.is_empty() {
            (
                lang.pick(
                    "n Download · drag files here to import",
                    "n 下载版本 · 也可以直接拖入文件",
                ),
                p.cyan,
            )
        } else if account.is_none() {
            (
                lang.pick("5 Accounts · 2 Instances", "5 管理账号 · 2 切换实例"),
                p.cyan,
            )
        } else if !app.java_probing
            && (app.java_major.is_none() || current.is_some_and(|v| v.java_major > app.java_major))
        {
            (
                lang.pick("6 Java settings · 9 tools", "6 检查 Java 设置 · 9 安装"),
                p.gold,
            )
        } else {
            (
                lang.pick("2 Switch instance · 6 Settings", "2 切换实例 · 6 启动设置"),
                p.cyan,
            )
        };
        lines.push(line(&format!("  {next}"), color));
    }
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(p.surface)),
        left,
    );

    // Right CTA card + concise runtime specs
    let (cta_icon, cta_title, cta_hint, cta_color) = if let Some(job) = job {
        if job.cancel_requested {
            (
                "…",
                lang.pick("CANCELLING", "正在取消"),
                lang.pick("Please wait", "请稍候"),
                p.gold,
            )
        } else {
            (
                "…",
                lang.pick("TASK ACTIVE", "任务进行中"),
                lang.pick("j panel · c stop", "j 面板 · c 取消"),
                p.gold,
            )
        }
    } else if app.versions.is_empty() {
        (
            "↓",
            lang.pick("DOWNLOAD", "下载版本"),
            lang.pick("Enter / n", "回车 / n"),
            p.gold,
        )
    } else if current.is_none() {
        (
            "▤",
            lang.pick("SELECT INSTANCE", "选择实例"),
            lang.pick("Enter / 2", "回车 / 2"),
            p.cyan,
        )
    } else if account.is_none() {
        (
            "◉",
            lang.pick("ADD ACCOUNT", "添加账号"),
            lang.pick("Enter / 5", "回车 / 5"),
            p.cyan,
        )
    } else {
        (
            "▶",
            lang.pick("LAUNCH GAME", "启动游戏"),
            lang.pick("enter / click", "回车 / 点击"),
            p.green,
        )
    };
    let cta_bg = cta_color;
    let action_area = Rect {
        x: right.x,
        y: right.y,
        width: right.width,
        height: right.height.min(4),
    };
    let action_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(cta_bg).bg(cta_bg))
        .style(Style::default().bg(cta_bg));
    let action_inner = action_block.inner(action_area);
    frame.render_widget(action_block, action_area);
    if job.is_none() {
        register_mouse(action_area, MouseAction::DashboardPrimary);
    }
    let button_lines = vec![
        Line::from(vec![
            Span::styled(
                format!("{cta_icon} "),
                Style::default()
                    .fg(p.bg)
                    .bg(cta_bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                cta_title,
                Style::default()
                    .fg(p.bg)
                    .bg(cta_bg)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![Span::styled(
            cta_hint,
            Style::default().fg(p.bg).bg(cta_bg),
        )]),
    ];
    frame.render_widget(
        Paragraph::new(button_lines)
            .alignment(Alignment::Center)
            .style(Style::default().bg(cta_bg)),
        action_inner,
    );

    if right.height > 4 {
        let detail_area = Rect {
            x: right.x,
            y: right.y + 4,
            width: right.width,
            height: right.height.saturating_sub(4),
        };
        let src_label = match app.settings.source.as_str() {
            "official" => lang.pick("Official", "官方"),
            "bmcl" => "BMCLAPI",
            _ => lang.pick("Auto", "自动"),
        };
        let details = vec![
            Line::from(vec![
                Span::styled(
                    lang.pick("RAM   ", "内存  "),
                    Style::default().fg(p.text_faint).bg(p.surface),
                ),
                Span::styled(
                    app.settings.ram_label(),
                    Style::default()
                        .fg(p.gold)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  ·  {}t", app.settings.threads),
                    Style::default().fg(p.text_faint).bg(p.surface),
                ),
            ]),
            Line::from(vec![
                Span::styled(
                    lang.pick("SRC   ", "镜像  "),
                    Style::default().fg(p.text_faint).bg(p.surface),
                ),
                Span::styled(src_label, Style::default().fg(p.cyan).bg(p.surface)),
                Span::styled(
                    if app.settings.chunked_download {
                        lang.pick(" · chunked", " · 分片")
                    } else {
                        ""
                    },
                    Style::default().fg(p.text_faint).bg(p.surface),
                ),
            ]),
        ];
        frame.render_widget(
            Paragraph::new(details).style(Style::default().bg(p.surface)),
            detail_area,
        );
    }
}

fn guided_checklist(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        lang.pick(
            "QUICK START CHECKLIST · GUIDED MODE",
            "新手引导清单 · 引导模式",
        ),
        p.gold,
        false,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 2 {
        return;
    }

    let has_account = app.current_account().is_some();
    let has_version = !app.versions.is_empty();
    let has_loader = app.active_loader().is_some();
    let busy = app.job.as_ref().is_some_and(|j| j.is_running());
    let ready = has_account && app.current_version().is_some() && !busy;

    let steps = [
        (
            has_account,
            "a",
            lang.pick("1. Add an account", "1. 添加账号"),
            if has_account {
                app.current_account()
                    .map(|a| a.username.clone())
                    .unwrap_or_default()
            } else {
                lang.pick("Microsoft, external or offline", "微软、外置或离线档案")
                    .into()
            },
            QuickAction::Accounts,
        ),
        (
            has_version,
            "n",
            lang.pick("2. Download Minecraft", "2. 下载 Minecraft"),
            if has_version {
                app.settings.active_version.clone().unwrap_or_default()
            } else {
                lang.pick("Pick any release or snapshot", "选择正式版或快照版本")
                    .into()
            },
            QuickAction::Download,
        ),
        (
            has_loader,
            "i",
            lang.pick("3. Mod loader (optional)", "3. 安装加载器（可选）"),
            app.active_loader().unwrap_or_else(|| {
                lang.pick(
                    "Fabric / Quilt / NeoForge / Forge",
                    "Fabric / Quilt / NeoForge / Forge",
                )
                .into()
            }),
            QuickAction::Loader,
        ),
        (
            ready,
            "enter",
            lang.pick("4. Launch & play!", "4. 启动游戏！"),
            if busy {
                lang.pick("Wait for the current task", "请等待当前任务完成")
                    .into()
            } else if ready {
                lang.pick("Press Enter for launch checks", "按回车进入启动检查")
                    .into()
            } else {
                lang.pick("Complete steps 1 & 2 first", "请先完成第 1、2 步")
                    .into()
            },
            QuickAction::Doctor,
        ),
    ];

    for (row_idx, (done, key, title, detail, action)) in steps.iter().enumerate() {
        if row_idx as u16 >= inner.height {
            break;
        }
        let y = inner.y + row_idx as u16;
        let row_rect = Rect {
            x: inner.x,
            y,
            width: inner.width,
            height: 1,
        };
        let icon = if *done { "✓" } else { "○" };
        let color = if *done { p.green } else { p.gold };
        let line = Line::from(vec![
            Span::styled(
                format!(" {icon} "),
                Style::default()
                    .fg(color)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                theme::pad_width(title, 26),
                Style::default()
                    .fg(if *done { p.text_dim } else { p.text })
                    .bg(p.surface)
                    .add_modifier(if *done {
                        Modifier::empty()
                    } else {
                        Modifier::BOLD
                    }),
            ),
            Span::styled(
                format!(" [{key}] "),
                Style::default()
                    .fg(p.text)
                    .bg(p.surface_hi)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    " {}",
                    theme::truncate_width(detail, inner.width.saturating_sub(38) as usize)
                ),
                Style::default().fg(p.text_faint).bg(p.surface),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(p.surface)),
            row_rect,
        );
        if row_idx < 3 {
            register_mouse(row_rect, MouseAction::QuickAction(*action));
        } else if !busy {
            register_mouse(row_rect, MouseAction::DashboardPrimary);
        }
    }
}

fn expert_middle(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    if area.height >= 7 {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(5), Constraint::Length(3)])
            .split(area);
        stats(frame, app, rows[0], t);
        expert_cli_bar(frame, app, rows[1], p);
    } else {
        stats(frame, app, area, t);
    }
}

fn expert_cli_bar(frame: &mut Frame, app: &App, area: Rect, p: &theme::Palette) {
    let lang = app.lang();
    let version = app
        .settings
        .active_version
        .clone()
        .unwrap_or_else(|| "<version>".into());
    let mut cmd = format!(
        "hot-rs-launcher play -v {version} --ram {} --threads {}",
        app.settings.ram_label().replace(' ', ""),
        app.settings.threads
    );
    if let Some(loader) = app.active_loader_id() {
        cmd.push_str(&format!(" --{loader}"));
    }
    if app.settings.gc != "auto" {
        cmd.push_str(&format!(" --gc {}", app.settings.gc));
    }
    if app.settings.fullscreen {
        cmd.push_str(" --fullscreen");
    }
    if app.settings.max_speed_bps > 0 {
        cmd.push_str(&format!(" --max-speed {}", app.settings.max_speed_bps));
    }
    if !app.settings.chunked_download {
        cmd.push_str(" --no-chunked");
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(p.border).bg(p.surface))
        .title(Span::styled(
            format!(
                " {} ",
                lang.pick("LIVE CLI EQUIVALENT", "实时等效 CLI 命令")
            ),
            Style::default()
                .fg(p.purple)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(p.surface));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height > 0 {
        let line = Line::from(vec![
            Span::styled(
                " $ ",
                Style::default()
                    .fg(p.green)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                theme::truncate_chars(&cmd, inner.width.saturating_sub(4) as usize),
                Style::default().fg(p.lime).bg(p.surface),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(p.surface)),
            inner,
        );
    }
}

fn stats(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Ratio(1, 4),
            Constraint::Ratio(1, 4),
            Constraint::Ratio(1, 4),
            Constraint::Ratio(1, 4),
        ])
        .split(area);
    let lang = app.lang();
    let latest = app
        .versions
        .first()
        .map(|row| row.id.clone())
        .unwrap_or_else(|| lang.pick("none", "无").into());
    let active_mods = app.current_version();
    let mods_value = active_mods
        .map(|row| format!("{}", row.mods_enabled))
        .unwrap_or_else(|| "0".into());
    let mods_hint = if !app.mod_updates.is_empty() {
        if lang == Lang::Chinese {
            format!("{} 个可更新 · 按 u", app.mod_updates.len())
        } else {
            format!("↑{} press u", app.mod_updates.len())
        }
    } else {
        active_mods
            .map(|row| format!("{} {}", row.mods_disabled, lang.pick("disabled", "已禁用")))
            .unwrap_or_else(|| lang.pick("no version", "无版本").into())
    };
    let java_value = if app.java_probing {
        format!(
            "{}{}",
            lang.pick("detecting", "检测中"),
            ".".repeat((app.frame as usize / 8) % 4)
        )
    } else if let Some(major) = app.java_major {
        format!("Java {major}")
    } else {
        lang.pick("not found", "未找到").into()
    };
    let java_hint = if app.java_probing {
        lang.pick("scanning system…", "正在扫描…").to_string()
    } else {
        app.java_path
            .as_deref()
            .and_then(|path| {
                Path::new(path)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| lang.pick("install via Tools (9)", "可在工具页安装").into())
    };
    let mem_hint = match app.host_memory_mb {
        Some(host) => format!(
            "{:.0} GB {} · {}t",
            host as f64 / 1024.0,
            lang.pick("host", "物理"),
            app.settings.threads
        ),
        None => format!("{} {}", app.settings.threads, lang.pick("threads", "线程")),
    };

    stat_card(
        frame,
        chunks[0],
        lang.pick("VERSIONS", "版本"),
        &format!("{}", app.versions.len()),
        &latest,
        p.cyan,
        t,
    );
    register_mouse(chunks[0], MouseAction::StatVersions);
    stat_card(
        frame,
        chunks[1],
        lang.pick("MODS ACTIVE", "已启用模组"),
        &mods_value,
        &mods_hint,
        p.purple,
        t,
    );
    register_mouse(chunks[1], MouseAction::StatMods);
    stat_card(
        frame,
        chunks[2],
        lang.pick("MEMORY", "内存"),
        &app.settings.ram_label(),
        &mem_hint,
        p.gold,
        t,
    );
    register_mouse(chunks[2], MouseAction::StatSettings);
    stat_card(
        frame,
        chunks[3],
        lang.pick("JAVA", "JAVA"),
        &java_value,
        &java_hint,
        p.blue,
        t,
    );
    register_mouse(chunks[3], MouseAction::StatSettings);
}

fn stat_card(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    value: &str,
    hint_text: &str,
    color: Color,
    t: f64,
) {
    let p = theme::palette();
    let block = mini_panel(label, color, t);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = vec![
        Line::from(vec![Span::styled(
            value.to_string(),
            Style::default()
                .fg(theme::mix(color, p.text, 0.15))
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(vec![Span::styled(
            theme::truncate_chars(hint_text, inner.width as usize),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]),
    ];
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(p.surface)),
        inner,
    );
}

fn quick_actions(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        lang.pick("QUICK ACTIONS", "快捷操作"),
        p.cyan,
        false,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width < 12 {
        return;
    }

    let items: [(&str, &str, Color, QuickAction); 8] = [
        (
            "n",
            lang.pick("Download MC", "下载版本"),
            p.green,
            QuickAction::Download,
        ),
        (
            "i",
            lang.pick("Mod Loader", "安装加载器"),
            p.purple,
            QuickAction::Loader,
        ),
        (
            "s",
            lang.pick("Modrinth", "探索 Modrinth"),
            p.cyan,
            QuickAction::SearchMods,
        ),
        ("C", "CurseForge", p.orange, QuickAction::CurseForge),
        (
            "5",
            lang.pick("Accounts", "管理账号"),
            p.cyan,
            QuickAction::Accounts,
        ),
        (
            "t",
            lang.pick("Mirror Speedtest", "镜像测速"),
            p.gold,
            QuickAction::Speedtest,
        ),
        (
            "d",
            lang.pick("Env Doctor", "环境诊断"),
            p.blue,
            QuickAction::Doctor,
        ),
        (
            "6",
            lang.pick("Preferences", "偏好设置"),
            p.text_dim,
            QuickAction::Settings,
        ),
    ];

    for (idx, (key, title, color, action)) in items.iter().enumerate() {
        if idx as u16 >= inner.height {
            break;
        }
        let row = Rect {
            x: inner.x,
            y: inner.y + idx as u16,
            width: inner.width,
            height: 1,
        };
        let line = Line::from(vec![
            Span::styled(" ", Style::default().bg(p.surface)),
            Span::styled(
                format!(" {key} "),
                Style::default()
                    .fg(p.bg)
                    .bg(*color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    " {}",
                    theme::truncate_chars(title, inner.width.saturating_sub(6) as usize)
                ),
                Style::default().fg(p.text_dim).bg(p.surface),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(p.surface)),
            row,
        );
        register_mouse(row, MouseAction::QuickAction(*action));
    }
}

fn activity(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let block = panel(
        if app.lang() == Lang::Chinese {
            "最近活动 · l 查看完整日志"
        } else {
            "RECENT ACTIVITY  ·  l for the full log"
        },
        p.pink,
        false,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    register_mouse(area, MouseAction::DashboardActivity);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    if app.logs.is_empty() {
        empty_state(
            frame,
            area,
            "≡",
            app.lang().pick("Quiet in here", "暂无记录"),
            &[app.lang().pick(
                "Actions and background jobs appear here.",
                "操作和后台任务会显示在这里。",
            )],
            p.pink,
            t,
        );
        return;
    }
    let visible = inner.height as usize;
    let start = app.logs.len().saturating_sub(visible);
    let lines: Vec<Line> = app.logs[start..]
        .iter()
        .map(|log| log_line(log, inner.width))
        .collect();
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(p.surface)),
        inner,
    );
}

// ── versions ──────────────────────────────────────────────────────

fn versions(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let (left, right) = split_master_detail(area, 44);
    list_versions(frame, app, left, t);
    version_detail(frame, app, right, t);
}

fn list_versions(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let visible_indices = app.filtered_version_indices();
    let selected_pos = visible_indices
        .iter()
        .position(|idx| *idx == app.version_sel)
        .unwrap_or(0);
    let filter_active = app.versions_filtering || !app.versions_filter.value().is_empty();
    let count_label = if !app.versions_filter.value().is_empty() {
        format!("{}/{}", visible_indices.len(), app.versions.len())
    } else if !app.versions.is_empty() {
        scroll_tag(selected_pos, visible_indices.len())
    } else {
        "0".into()
    };
    let block = panel(
        format!("{} · {count_label}", lang.pick("INSTALLED", "已安装")),
        p.cyan,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if app.versions.is_empty() {
        empty_state(
            frame,
            area,
            "▤",
            lang.pick("No versions installed", "尚未安装版本"),
            &[
                lang.pick(
                    "Press n to browse Minecraft versions, or I to import .mrpack.",
                    "按 n 浏览 Minecraft 版本，或按 I 导入 .mrpack 整合包。",
                ),
                lang.pick(
                    "Downloads verify SHA-1 inline and cache automatically.",
                    "下载自动流式校验 SHA-1 并智能缓存。",
                ),
            ],
            p.cyan,
            t,
        );
        return;
    }
    let list_area = if filter_active && inner.height >= 2 {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);
        let filter_line = Line::from(
            std::iter::once(Span::styled(
                " ⌕ ",
                Style::default()
                    .fg(if app.versions_filtering {
                        p.cyan
                    } else {
                        p.text_faint
                    })
                    .bg(p.surface_alt)
                    .add_modifier(Modifier::BOLD),
            ))
            .chain(
                input_line(
                    &app.versions_filter,
                    rows[0].width.saturating_sub(4),
                    app.versions_filtering,
                    t,
                    p.surface_alt,
                    lang.pick(
                        "filter instances… (enter done · esc clear)",
                        "筛选实例…（回车确认 · esc 清除）",
                    ),
                )
                .spans,
            )
            .collect::<Vec<_>>(),
        );
        frame.render_widget(
            Paragraph::new(filter_line).style(Style::default().bg(p.surface_alt)),
            rows[0],
        );
        rows[1]
    } else {
        inner
    };
    if visible_indices.is_empty() {
        empty_state(
            frame,
            list_area,
            "⌕",
            lang.pick("No matching instances", "没有匹配的实例"),
            &[lang.pick("Press esc to clear the filter.", "按 esc 清除筛选条件。")],
            p.cyan,
            t,
        );
        return;
    }
    let items: Vec<ListItem> = visible_indices
        .iter()
        .map(|&index| {
            let row = &app.versions[index];
            let active = app
                .settings
                .active_version
                .as_deref()
                .is_some_and(|value| value == row.id);
            let selection = index == app.version_sel;
            let row_bg = if selection {
                theme::mix(p.surface, p.cyan, 0.16)
            } else {
                p.surface
            };
            let width = list_area.width as usize;
            let marker = if active {
                "●"
            } else if row.has_overrides {
                "◈"
            } else {
                "○"
            };
            let loader = row
                .loaders
                .first()
                .map(|value| shorten_loader(value))
                .unwrap_or_else(|| "—".into());
            let mods = if row.mods_enabled + row.mods_disabled > 0 {
                format!(
                    "{}{}",
                    row.mods_enabled + row.mods_disabled,
                    lang.pick("m", "个")
                )
            } else {
                String::new()
            };
            let right = format!("{}{:>4}", theme::fit_width(&loader, 4), mods);
            let right_w = theme::display_width(&right);
            let id_width = width.saturating_sub(right_w + 5);
            let line = Line::from(vec![
                Span::styled(
                    format!(" {marker} "),
                    Style::default()
                        .fg(if active {
                            p.green
                        } else if row.has_overrides {
                            p.gold
                        } else {
                            p.text_faint
                        })
                        .bg(row_bg),
                ),
                Span::styled(
                    theme::fit_width(&row.id, id_width),
                    Style::default()
                        .fg(if selection { p.text } else { p.text_dim })
                        .bg(row_bg)
                        .add_modifier(if selection {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    right,
                    Style::default()
                        .fg(if selection { p.cyan } else { p.text_faint })
                        .bg(row_bg),
                ),
            ]);
            ListItem::new(line)
        })
        .collect();
    let list = List::new(items)
        .highlight_symbol("▌")
        .highlight_style(Style::default().bg(theme::mix(p.surface, p.cyan, 0.16)))
        .style(Style::default().bg(p.surface));
    let visible = list_area.height as usize;
    let offset = window_offset(selected_pos, visible_indices.len(), visible);
    let mut state = ListState::default()
        .with_offset(offset)
        .with_selected(Some(selected_pos));
    frame.render_stateful_widget(list, list_area, &mut state);
    let count = visible.min(visible_indices.len().saturating_sub(offset));
    for slot in 0..count {
        register_mouse(
            Rect {
                x: list_area.x,
                y: list_area.y + slot as u16,
                width: list_area.width,
                height: 1,
            },
            MouseAction::VersionsRow(offset + slot),
        );
    }
}

fn version_detail(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        lang.pick("VERSION DETAIL", "版本详情"),
        p.cyan,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(row) = app.selected_version() else {
        empty_state(
            frame,
            area,
            "▤",
            lang.pick("Select a version", "选择一个版本"),
            &[lang.pick(
                "Installed versions and their loader state appear here.",
                "这里显示已安装版本及其加载器状态。",
            )],
            p.cyan,
            t,
        );
        return;
    };
    if inner.height < 4 {
        return;
    }
    let is_active = app
        .settings
        .active_version
        .as_deref()
        .is_some_and(|value| value == row.id);
    let version_dir = app.game_dir.join("versions").join(&row.id);
    let mut header_spans = vec![
        Span::styled(
            row.id.clone(),
            Style::default()
                .fg(theme::mix(p.cyan, p.text, 0.15))
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ", Style::default().bg(p.surface)),
        soft_badge(
            match row.kind.as_str() {
                "release" => lang.pick("release", "正式版"),
                "snapshot" => lang.pick("snapshot", "快照"),
                other => other,
            }
            .to_string(),
            match row.kind.as_str() {
                "release" => p.green,
                "snapshot" => p.gold,
                _ => p.purple,
            },
            p.surface_alt,
        ),
    ];
    if is_active {
        header_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
        header_spans.push(badge(lang.pick("ACTIVE", "当前"), p.green, p.surface));
    }
    if row.has_overrides {
        header_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
        header_spans.push(badge(lang.pick("CUSTOM", "独立配置"), p.gold, p.surface));
    }

    let mut lines = vec![Line::from(header_spans), Line::from("")];
    lines.push(kv(
        lang.pick("Loader", "加载器"),
        if row.loaders.is_empty() {
            lang.pick("Vanilla", "原版").into()
        } else {
            row.loaders.join(" + ")
        },
        p.purple,
    ));
    lines.push(kv(
        lang.pick("Mods", "模组"),
        format!(
            "{} {} · {} {}",
            row.mods_enabled,
            lang.pick("enabled", "启用"),
            row.mods_disabled,
            lang.pick("disabled", "禁用")
        ),
        p.purple,
    ));
    lines.push(kv(
        lang.pick("Java", "Java"),
        row.java_major
            .map(|major| format!("Java {major}"))
            .unwrap_or_else(|| lang.pick("unknown", "未知").into()),
        p.green,
    ));
    lines.push(kv(
        lang.pick("Playtime", "游玩时长"),
        if lang == Lang::Chinese {
            format!(
                "{} · {} 次启动",
                theme::format_playtime(row.play_time_secs, true),
                row.launch_count
            )
        } else {
            format!(
                "{} · {} launch(es)",
                theme::format_playtime(row.play_time_secs, false),
                row.launch_count
            )
        },
        p.cyan,
    ));
    if let Some(summary) = row.override_summary.as_deref() {
        lines.push(kv(
            lang.pick("Overrides", "独立覆盖"),
            summary.to_string(),
            p.gold,
        ));
    }
    if let Some(notes) = row.notes.as_deref() {
        lines.push(kv(
            lang.pick("Notes", "备注"),
            theme::truncate_chars(notes, inner.width.saturating_sub(16) as usize),
            p.text_dim,
        ));
    }
    lines.push(kv(
        lang.pick("Size", "占用空间"),
        format!(
            "{} ({} {})",
            theme::format_bytes(row.total_size),
            lang.pick("jar", "核心"),
            if row.jar_size == 0 {
                lang.pick("missing", "缺失").into()
            } else {
                theme::format_bytes(row.jar_size)
            }
        ),
        if row.jar_size == 0 { p.red } else { p.text_dim },
    ));
    if row.base != row.id {
        lines.push(kv(
            lang.pick("Based on", "基于版本"),
            row.base.clone(),
            p.cyan,
        ));
    }
    lines.push(kv(
        lang.pick("Modified", "修改时间"),
        age_label(lang, row.age),
        p.text_dim,
    ));
    lines.push(kv(
        lang.pick("Directory", "目录"),
        theme::truncate_chars(
            &version_dir.display().to_string(),
            inner.width.saturating_sub(15) as usize,
        ),
        p.text_faint,
    ));
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        solid_badge("enter", p.green),
        Span::styled(
            lang.pick(" play  ", " 启动  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("K", p.gold),
        Span::styled(
            lang.pick(" config  ", " 实例配置  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("o", p.cyan),
        Span::styled(
            lang.pick(" options.txt  ", " 游戏选项  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("L", p.pink),
        Span::styled(
            lang.pick(" logs", " 日志"),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
    ]));
    lines.push(Line::from(vec![
        solid_badge("i", p.cyan),
        Span::styled(
            lang.pick(" loader  ", " 加载器  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("I", p.purple),
        Span::styled(
            lang.pick(" import  ", " 导入  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("e", p.purple),
        Span::styled(
            lang.pick(" export  ", " 导出  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("B", p.blue),
        Span::styled(
            lang.pick(" backup", " 备份"),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
    ]));
    lines.push(Line::from(vec![
        solid_badge("R/c", p.blue),
        Span::styled(
            lang.pick(" rename/copy  ", " 重命名/复制  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("f", p.text_dim),
        Span::styled(
            lang.pick(" filter  ", " 筛选  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("d", p.red),
        Span::styled(
            lang.pick(" delete", " 删除"),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
    ]));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
        inner,
    );
}

// ── mods ──────────────────────────────────────────────────────────

fn instance_actions(frame: &mut Frame, app: &App, area: Rect) -> Rect {
    if area.height < 12 || area.width < 58 {
        return area;
    }
    let [row, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
    let [switch, config, options] = Layout::horizontal([
        Constraint::Min(16),
        Constraint::Length(22),
        Constraint::Length(20),
    ])
    .areas(row);
    let p = theme::palette();
    let lang = app.lang();
    for (rect, text, color, action) in [
        (
            switch,
            lang.pick(" F6  Switch", " F6  切换实例").to_owned(),
            p.cyan,
            MouseAction::PickInstance,
        ),
        (
            config,
            lang.pick(" F7  Instance settings", " F7  实例启动设置")
                .to_owned(),
            p.purple,
            MouseAction::InstanceConfigShortcut,
        ),
        (
            options,
            lang.pick(" F8  Game options", " F8  游戏选项").to_owned(),
            p.orange,
            MouseAction::GameOptionsShortcut,
        ),
    ] {
        frame.render_widget(
            Paragraph::new(text).style(
                Style::default()
                    .fg(color)
                    .bg(theme::mix(p.surface, color, 0.09)),
            ),
            rect,
        );
        register_mouse(rect, action);
    }
    body
}

fn mods(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let area = instance_actions(frame, app, area);
    let (left, right) = split_master_detail(area, 52);
    list_mods(frame, app, left, t);
    mod_detail(frame, app, right, t);
}

fn list_mods(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let version = app
        .settings
        .active_version
        .clone()
        .unwrap_or_else(|| lang.pick("no version", "无版本").into());
    let enabled = app.mods.iter().filter(|row| row.enabled).count();
    let disabled = app.mods.len() - enabled;
    let visible_indices = app.filtered_mod_indices();
    let selected_pos = visible_indices
        .iter()
        .position(|idx| *idx == app.mod_sel)
        .unwrap_or(0);
    let filter_active = app.mods_filtering || !app.mods_filter.value().is_empty();
    let checking = if app.updates_loading {
        if lang == Lang::Chinese {
            " · 检查更新…"
        } else {
            " · checking updates…"
        }
    } else {
        ""
    };
    let filter_tag = if !app.mods_filter.value().is_empty() {
        format!(" · {}/{}", visible_indices.len(), app.mods.len())
    } else if !app.mods.is_empty() {
        format!(" · {}", scroll_tag(selected_pos, visible_indices.len()))
    } else {
        String::new()
    };
    let block = panel(
        format!(
            "{} · {version} · {enabled} {} / {disabled} {}{filter_tag}{checking}",
            lang.pick("MODS", "模组"),
            lang.pick("on", "启用"),
            lang.pick("off", "禁用")
        ),
        p.purple,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if app.settings.active_version.is_none() {
        empty_state(
            frame,
            area,
            "❖",
            lang.pick("No active version", "没有活跃版本"),
            &[lang.pick(
                "Download a version, then install mods.",
                "先下载一个版本，再安装模组。",
            )],
            p.purple,
            t,
        );
        return;
    }
    if app.mods.is_empty() {
        empty_state(
            frame,
            area,
            "❖",
            lang.pick("No mods installed", "尚未安装模组"),
            &[
                lang.pick("Press s to search Modrinth.", "按 s 搜索 Modrinth。"),
                lang.pick(
                    "Mods install into this version's mods folder.",
                    "模组会安装到此版本的 mods 目录。",
                ),
            ],
            p.purple,
            t,
        );
        return;
    }
    let list_area = if filter_active && inner.height >= 2 {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);
        let filter_line = Line::from(
            std::iter::once(Span::styled(
                " ⌕ ",
                Style::default()
                    .fg(if app.mods_filtering {
                        p.purple
                    } else {
                        p.text_faint
                    })
                    .bg(p.surface_alt)
                    .add_modifier(Modifier::BOLD),
            ))
            .chain(
                input_line(
                    &app.mods_filter,
                    rows[0].width.saturating_sub(4),
                    app.mods_filtering,
                    t,
                    p.surface_alt,
                    lang.pick(
                        "filter mods (name/id/enabled/disabled/update)…",
                        "筛选模组（名称/ID/enabled/disabled/update）…",
                    ),
                )
                .spans,
            )
            .collect::<Vec<_>>(),
        );
        frame.render_widget(
            Paragraph::new(filter_line).style(Style::default().bg(p.surface_alt)),
            rows[0],
        );
        rows[1]
    } else {
        inner
    };
    if visible_indices.is_empty() {
        empty_state(
            frame,
            list_area,
            "⌕",
            lang.pick("No matching mods", "没有匹配的模组"),
            &[lang.pick("Press esc to clear the filter.", "按 esc 清除筛选条件。")],
            p.purple,
            t,
        );
        return;
    }
    let items: Vec<ListItem> = visible_indices
        .iter()
        .map(|&index| {
            let row = &app.mods[index];
            let selection = index == app.mod_sel;
            let bg = if selection {
                theme::mix(p.surface, p.purple, 0.16)
            } else {
                p.surface
            };
            let status = if row.enabled { "●" } else { "○" };
            let color = if row.enabled { p.green } else { p.text_faint };
            let max = list_area.width.saturating_sub(14) as usize;
            let line = Line::from(vec![
                Span::styled(format!(" {status} "), Style::default().fg(color).bg(bg)),
                Span::styled(
                    theme::fit_width(&row.display, max),
                    Style::default()
                        .fg(if row.enabled { p.text } else { p.text_dim })
                        .bg(bg)
                        .add_modifier(if selection {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    if row.update.is_some() { "↑ " } else { "  " },
                    Style::default()
                        .fg(if row.update.is_some() { p.gold } else { bg })
                        .bg(bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{:>7}", short_bytes(row.size)),
                    Style::default()
                        .fg(if selection { p.purple } else { p.text_faint })
                        .bg(bg),
                ),
            ]);
            ListItem::new(line)
        })
        .collect();
    let list = List::new(items)
        .highlight_symbol("▌")
        .highlight_style(Style::default().bg(theme::mix(p.surface, p.purple, 0.16)))
        .style(Style::default().bg(p.surface));
    let visible = list_area.height as usize;
    let offset = window_offset(selected_pos, visible_indices.len(), visible);
    let mut state = ListState::default()
        .with_offset(offset)
        .with_selected(Some(selected_pos));
    frame.render_stateful_widget(list, list_area, &mut state);
    let count = visible.min(visible_indices.len().saturating_sub(offset));
    for slot in 0..count {
        register_mouse(
            Rect {
                x: list_area.x,
                y: list_area.y + slot as u16,
                width: list_area.width,
                height: 1,
            },
            MouseAction::ModsRow(offset + slot),
        );
    }
}

fn mod_detail(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        lang.pick("MOD DETAIL", "模组详情"),
        p.purple,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(row) = app.selected_mod() else {
        empty_state(
            frame,
            area,
            "❖",
            lang.pick("Select a mod", "选择一个模组"),
            &[
                lang.pick("Space toggles a mod.", "空格启用 / 禁用模组。"),
                lang.pick("x removes it from this version.", "x 从当前版本中卸载。"),
            ],
            p.purple,
            t,
        );
        return;
    };
    let mods_dir = app
        .settings
        .active_version
        .as_deref()
        .map(|version| app.game_dir.join("versions").join(version).join("mods"));
    let heading = row
        .meta
        .as_ref()
        .and_then(|m| m.name.as_deref())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| row.display.strip_suffix(".jar").unwrap_or(&row.display));
    let mut status_spans = vec![
        if row.enabled {
            badge(lang.pick("ENABLED", "已启用"), p.green, p.surface)
        } else {
            badge(lang.pick("DISABLED", "已禁用"), p.gold, p.surface)
        },
        Span::styled("  ", Style::default().bg(p.surface)),
        Span::styled(
            theme::format_bytes(row.size),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
    ];
    if let Some(loader) = row.meta.as_ref().and_then(|m| m.loader.as_deref()) {
        status_spans.push(Span::styled("  ", Style::default().bg(p.surface)));
        status_spans.push(soft_badge(loader.to_string(), p.purple, p.surface_alt));
    }
    let mut lines = vec![
        Line::from(vec![Span::styled(
            theme::truncate_width(heading, inner.width.saturating_sub(2) as usize),
            Style::default()
                .fg(theme::mix(p.purple, p.text, 0.15))
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(""),
        Line::from(status_spans),
        Line::from(""),
    ];
    if let Some(meta) = row.meta.as_ref() {
        if let Some(id) = meta.id.as_deref() {
            lines.push(kv(lang.pick("Mod ID", "模组 ID"), id.to_string(), p.cyan));
        }
        if let Some(ver) = meta.version.as_deref() {
            lines.push(kv(lang.pick("Version", "版本"), ver.to_string(), p.green));
        }
        if !meta.authors.is_empty() {
            lines.push(kv(
                lang.pick("Authors", "作者"),
                theme::truncate_width(
                    &meta.authors.join(", "),
                    inner.width.saturating_sub(14) as usize,
                ),
                p.text_dim,
            ));
        }
        if let Some(desc) = meta.description.as_deref().filter(|d| !d.trim().is_empty()) {
            lines.push(kv(
                lang.pick("Summary", "简介"),
                theme::truncate_width(
                    &theme::one_line(desc, 160),
                    inner.width.saturating_sub(14) as usize,
                ),
                p.text_faint,
            ));
        }
    }
    lines.push(kv(
        lang.pick("File", "文件"),
        theme::one_line(&row.file, 200),
        p.text_dim,
    ));
    lines.push(kv(
        lang.pick("Folder", "目录"),
        mods_dir
            .map(|path| {
                theme::truncate_width(
                    &path.display().to_string(),
                    inner.width.saturating_sub(14) as usize,
                )
            })
            .unwrap_or_default(),
        p.text_faint,
    ));
    if let Some(latest) = row.update.as_ref() {
        lines.push(kv(
            lang.pick("Update", "更新"),
            format!("→ {latest}"),
            p.gold,
        ));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        solid_badge("space", p.purple),
        Span::styled(
            lang.pick(" toggle  ", " 启用/禁用  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("E/D", p.cyan),
        Span::styled(
            lang.pick(" all on/off  ", " 全部启停  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("x", p.red),
        Span::styled(
            lang.pick(" uninstall", " 卸载"),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
    ]));
    lines.push(Line::from(vec![
        solid_badge("s", p.green),
        Span::styled(
            lang.pick(" Modrinth  ", " 浏览 Modrinth  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("f", p.text_dim),
        Span::styled(
            lang.pick(" filter  ", " 筛选  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("u/U", p.gold),
        Span::styled(
            lang.pick(" updates", " 更新"),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
    ]));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
        inner,
    );
}

// ── content (saves / resource packs / shaders) ───────────────────

fn content(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let area = instance_actions(frame, app, area);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(4)])
        .split(area);
    render_content_tabs(frame, app, rows[0]);
    let (left, right) = split_master_detail(rows[1], 46);
    content_list(frame, app, left, t);
    content_detail(frame, app, right, t);
}

fn render_content_tabs(frame: &mut Frame, app: &mut App, area: Rect) {
    let p = theme::palette();
    let lang = app.lang();
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
            Constraint::Ratio(1, 3),
        ])
        .split(area);
    for (index, kind) in ContentKind::ALL.iter().enumerate() {
        let active = *kind == app.content_kind;
        let color = p.orange;
        let bg = if active {
            theme::mix(p.surface, color, 0.2)
        } else {
            p.surface
        };
        let count = match kind {
            ContentKind::Saves => app.saves.len(),
            ContentKind::ResourcePacks => app.resourcepacks.len(),
            ContentKind::Shaders => app.shaders.len(),
        };
        let marker = if active { "▸" } else { " " };
        let label = format!(" {marker} {} · {count} ", kind.title(lang));
        let style = if active {
            Style::default()
                .fg(theme::mix(color, p.text, 0.25))
                .bg(bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(p.text_faint).bg(bg)
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(label, style)]))
                .style(Style::default().bg(bg)),
            chunks[index],
        );
        register_mouse(chunks[index], MouseAction::ContentTab(index));
    }
}

fn content_list(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let version = app
        .settings
        .active_version
        .clone()
        .unwrap_or_else(|| lang.pick("no version", "无版本").into());
    let title = match app.content_kind {
        ContentKind::Saves => format!(
            "{} · {} · {}",
            lang.pick("SAVES", "存档"),
            app.saves.len(),
            version
        ),
        ContentKind::ResourcePacks => {
            let enabled = app.resourcepacks.iter().filter(|pack| pack.enabled).count();
            format!(
                "{} · {} / {} · {}",
                lang.pick("RESOURCE PACKS", "资源包"),
                enabled,
                app.resourcepacks.len(),
                version
            )
        }
        ContentKind::Shaders => {
            let enabled = app.shaders.iter().filter(|shader| shader.enabled).count();
            format!(
                "{} · {} / {} · {}",
                lang.pick("SHADER PACKS", "光影包"),
                enabled,
                app.shaders.len(),
                version
            )
        }
    };
    let block = panel(title, p.orange, true, t, p.surface);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if app.settings.active_version.is_none() {
        empty_state(
            frame,
            area,
            "▣",
            lang.pick("No active version", "没有活跃版本"),
            &[lang.pick(
                "Select an installed instance first.",
                "请先选择一个已安装实例。",
            )],
            p.orange,
            t,
        );
        return;
    }
    match app.content_kind {
        ContentKind::Saves => {
            if app.saves.is_empty() {
                empty_state(
                    frame,
                    area,
                    "▣",
                    lang.pick("No worlds yet", "还没有存档"),
                    &[
                        lang.pick(
                            "Start the game once, or press i to import a world zip.",
                            "先启动一次游戏，或按 i 导入存档压缩包。",
                        ),
                        lang.pick(
                            "Backups are stored under backups/saves.",
                            "备份会保存在 backups/saves。",
                        ),
                    ],
                    p.orange,
                    t,
                );
                return;
            }
            let items: Vec<ListItem> = app
                .saves
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let selection = index == app.save_sel;
                    let bg = if selection {
                        theme::mix(p.surface, p.orange, 0.16)
                    } else {
                        p.surface
                    };
                    let icon = if row.has_icon { "◆" } else { "◇" };
                    let icon_color = if row.hardcore { p.red } else { p.orange };
                    let right = format!("{:>9}", short_bytes(row.size));
                    let width = inner.width.saturating_sub(14) as usize;
                    let line = Line::from(vec![
                        Span::styled(format!(" {icon} "), Style::default().fg(icon_color).bg(bg)),
                        Span::styled(
                            theme::fit_width(&row.name, width),
                            Style::default()
                                .fg(if selection { p.text } else { p.text_dim })
                                .bg(bg)
                                .add_modifier(if selection {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                        Span::styled(
                            right,
                            Style::default()
                                .fg(if selection { p.orange } else { p.text_faint })
                                .bg(bg),
                        ),
                    ]);
                    ListItem::new(line)
                })
                .collect();
            render_content_rows(frame, inner, items, app.saves.len(), app.save_sel, p.orange);
        }
        ContentKind::ResourcePacks => {
            if app.resourcepacks.is_empty() {
                empty_state(
                    frame,
                    area,
                    "▣",
                    lang.pick("No resource packs", "没有资源包"),
                    &[
                        lang.pick(
                            "Press d to browse Modrinth, or i to import a .zip or folder.",
                            "按 d 浏览 Modrinth，或按 i 导入 .zip 或文件夹。",
                        ),
                        lang.pick(
                            "Enabled packs are stored in options.txt.",
                            "启用的资源包会写入 options.txt。",
                        ),
                    ],
                    p.orange,
                    t,
                );
                return;
            }
            let items: Vec<ListItem> = app
                .resourcepacks
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let selection = index == app.pack_sel;
                    let bg = if selection {
                        theme::mix(p.surface, p.orange, 0.16)
                    } else {
                        p.surface
                    };
                    let (status, color) = if !row.valid {
                        ("✕", p.red)
                    } else if row.enabled {
                        ("●", p.green)
                    } else {
                        ("○", p.text_faint)
                    };
                    let right = format!("{:>9}", short_bytes(row.size));
                    let width = inner.width.saturating_sub(14) as usize;
                    let line = Line::from(vec![
                        Span::styled(format!(" {status} "), Style::default().fg(color).bg(bg)),
                        Span::styled(
                            theme::fit_width(&row.file, width),
                            Style::default()
                                .fg(if selection { p.text } else { p.text_dim })
                                .bg(bg)
                                .add_modifier(if selection {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                        Span::styled(
                            right,
                            Style::default()
                                .fg(if selection { p.orange } else { p.text_faint })
                                .bg(bg),
                        ),
                    ]);
                    ListItem::new(line)
                })
                .collect();
            render_content_rows(
                frame,
                inner,
                items,
                app.resourcepacks.len(),
                app.pack_sel,
                p.orange,
            );
        }
        ContentKind::Shaders => {
            if app.shaders.is_empty() {
                empty_state(
                    frame,
                    area,
                    "▣",
                    lang.pick("No shader packs", "没有光影包"),
                    &[
                        lang.pick(
                            "Press d to browse Modrinth, or i to import a .zip.",
                            "按 d 浏览 Modrinth，或按 i 导入 .zip。",
                        ),
                        lang.pick(
                            "Enabling writes shaderPack to options.txt.",
                            "启用状态会写入 options.txt 的 shaderPack。",
                        ),
                    ],
                    p.orange,
                    t,
                );
                return;
            }
            let items: Vec<ListItem> = app
                .shaders
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let selection = index == app.shader_sel;
                    let bg = if selection {
                        theme::mix(p.surface, p.orange, 0.16)
                    } else {
                        p.surface
                    };
                    let (status, color) = if row.enabled {
                        ("●", p.green)
                    } else {
                        ("○", p.text_faint)
                    };
                    let label = row.title.as_deref().unwrap_or(&row.file);
                    let right = format!("{:>9}", short_bytes(row.size));
                    let width = inner.width.saturating_sub(14) as usize;
                    let line = Line::from(vec![
                        Span::styled(format!(" {status} "), Style::default().fg(color).bg(bg)),
                        Span::styled(
                            theme::fit_width(label, width),
                            Style::default()
                                .fg(if selection { p.text } else { p.text_dim })
                                .bg(bg)
                                .add_modifier(if selection {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                        Span::styled(
                            right,
                            Style::default()
                                .fg(if selection { p.orange } else { p.text_faint })
                                .bg(bg),
                        ),
                    ]);
                    ListItem::new(line)
                })
                .collect();
            render_content_rows(
                frame,
                inner,
                items,
                app.shaders.len(),
                app.shader_sel,
                p.orange,
            );
        }
    }
}

fn render_content_rows(
    frame: &mut Frame,
    inner: Rect,
    items: Vec<ListItem>,
    len: usize,
    selected: usize,
    color: Color,
) {
    let p = theme::palette();
    let list = List::new(items)
        .highlight_symbol("▌")
        .highlight_style(Style::default().bg(theme::mix(p.surface, color, 0.16)))
        .style(Style::default().bg(p.surface));
    let visible = inner.height as usize;
    let offset = window_offset(selected, len, visible);
    let mut state = ListState::default()
        .with_offset(offset)
        .with_selected(Some(selected));
    frame.render_stateful_widget(list, inner, &mut state);
    let count = visible.min(len.saturating_sub(offset));
    for slot in 0..count {
        register_mouse(
            Rect {
                x: inner.x,
                y: inner.y + slot as u16,
                width: inner.width,
                height: 1,
            },
            MouseAction::ContentRow(offset + slot),
        );
    }
}

fn content_detail(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        lang.pick("CONTENT DETAIL", "内容详情"),
        p.orange,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    match app.content_kind {
        ContentKind::Saves => {
            let Some(save) = app.selected_save() else {
                empty_state(
                    frame,
                    area,
                    "▣",
                    lang.pick("Select a world", "选择一个存档"),
                    &[lang.pick(
                        "Back up or delete the selected world here.",
                        "在这里备份或删除所选存档。",
                    )],
                    p.orange,
                    t,
                );
                return;
            };
            let version = save
                .version
                .clone()
                .unwrap_or_else(|| lang.pick("unknown", "未知").to_string());
            let mode = save
                .game_type
                .map(|code| game_mode_label(code, lang == Lang::Chinese))
                .unwrap_or_else(|| lang.pick("unknown", "未知"));
            let age = save
                .modified
                .and_then(|time| std::time::SystemTime::now().duration_since(time).ok());
            let path = app
                .settings
                .active_version
                .as_deref()
                .map(|id| {
                    app.game_dir
                        .join("versions")
                        .join(id)
                        .join("saves")
                        .join(&save.folder)
                })
                .unwrap_or_default();
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        theme::truncate_chars(&save.name, inner.width.saturating_sub(2) as usize),
                        Style::default()
                            .fg(theme::mix(p.orange, p.text, 0.2))
                            .bg(p.surface)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("  ", Style::default().bg(p.surface)),
                    if save.hardcore {
                        badge(lang.pick("HARDCORE", "极限"), p.red, p.surface)
                    } else {
                        Span::styled("", Style::default().bg(p.surface))
                    },
                ]),
                Line::from(""),
                kv(
                    lang.pick("Folder", "文件夹"),
                    save.folder.clone(),
                    p.text_dim,
                ),
                kv(lang.pick("Version", "版本"), version, p.cyan),
                kv(
                    lang.pick("Game mode", "游戏模式"),
                    mode.to_string(),
                    p.purple,
                ),
                kv(
                    lang.pick("Size", "大小"),
                    theme::format_bytes(save.size),
                    p.gold,
                ),
                kv(
                    lang.pick("Modified", "修改时间"),
                    age_label(lang, age),
                    p.text_dim,
                ),
                kv(
                    lang.pick("Icon", "图标"),
                    if save.has_icon {
                        lang.pick("present", "有").to_string()
                    } else {
                        lang.pick("missing", "无").to_string()
                    },
                    p.text_faint,
                ),
                kv(
                    lang.pick("Path", "路径"),
                    theme::truncate_chars(
                        &path.display().to_string(),
                        inner.width.saturating_sub(14) as usize,
                    ),
                    p.text_faint,
                ),
                Line::from(""),
            ];
            push_content_hints(
                &mut lines,
                &[
                    ("b", lang.pick(" backup world", " 备份存档"), p.green),
                    ("i", lang.pick(" import world", " 导入存档"), p.cyan),
                    ("x", lang.pick(" delete world", " 删除存档"), p.red),
                    ("o", lang.pick(" open folder", " 打开目录"), p.text_dim),
                ],
            );
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: true })
                    .style(Style::default().bg(p.surface)),
                inner,
            );
        }
        ContentKind::ResourcePacks => {
            let Some(pack) = app.selected_resourcepack() else {
                empty_state(
                    frame,
                    area,
                    "▣",
                    lang.pick("Select a resource pack", "选择一个资源包"),
                    &[lang.pick(
                        "Toggle, import or delete packs here.",
                        "在这里启停、导入或删除资源包。",
                    )],
                    p.orange,
                    t,
                );
                return;
            };
            let state = if !pack.valid {
                badge(lang.pick("INVALID", "无效"), p.red, p.surface)
            } else if pack.enabled {
                badge(lang.pick("ENABLED", "已启用"), p.green, p.surface)
            } else {
                badge(lang.pick("DISABLED", "已禁用"), p.gold, p.surface)
            };
            let format = pack
                .pack_format
                .map(|value| format!("{value}"))
                .unwrap_or_else(|| "-".into());
            let path = app
                .settings
                .active_version
                .as_deref()
                .map(|id| {
                    app.game_dir
                        .join("versions")
                        .join(id)
                        .join("resourcepacks")
                        .join(&pack.file)
                })
                .unwrap_or_default();
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        theme::truncate_chars(&pack.file, inner.width.saturating_sub(2) as usize),
                        Style::default()
                            .fg(theme::mix(p.orange, p.text, 0.2))
                            .bg(p.surface)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("  ", Style::default().bg(p.surface)),
                    state,
                ]),
                Line::from(""),
                kv(lang.pick("Format", "格式"), format, p.cyan),
                kv(
                    lang.pick("Type", "类型"),
                    if pack.is_dir {
                        lang.pick("folder", "文件夹").to_string()
                    } else {
                        "zip".to_string()
                    },
                    p.purple,
                ),
                kv(
                    lang.pick("Size", "大小"),
                    theme::format_bytes(pack.size),
                    p.gold,
                ),
                kv(
                    lang.pick("Compatible", "兼容"),
                    if pack.incompatible {
                        lang.pick("marked incompatible", "标记为不兼容").to_string()
                    } else {
                        lang.pick("yes", "是").to_string()
                    },
                    if pack.incompatible { p.red } else { p.green },
                ),
                kv(
                    lang.pick("Path", "路径"),
                    theme::truncate_chars(
                        &path.display().to_string(),
                        inner.width.saturating_sub(14) as usize,
                    ),
                    p.text_faint,
                ),
                Line::from(""),
            ];
            if !pack.description.is_empty() {
                lines.push(Line::from(vec![Span::styled(
                    theme::truncate_chars(
                        &pack.description,
                        inner.width.saturating_sub(2) as usize,
                    ),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
                lines.push(Line::from(""));
            }
            push_content_hints(
                &mut lines,
                &[
                    ("space", lang.pick(" toggle", " 启停"), p.green),
                    ("d", lang.pick(" browse packs", " 浏览资源包"), p.cyan),
                    ("i", lang.pick(" import pack", " 导入资源包"), p.cyan),
                    ("x", lang.pick(" delete pack", " 删除资源包"), p.red),
                ],
            );
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: true })
                    .style(Style::default().bg(p.surface)),
                inner,
            );
        }
        ContentKind::Shaders => {
            let Some(shader) = app.selected_shader() else {
                empty_state(
                    frame,
                    area,
                    "▣",
                    lang.pick("Select a shader pack", "选择一个光影包"),
                    &[lang.pick(
                        "Toggle, browse or delete shader packs here.",
                        "在这里启停、浏览或删除光影包。",
                    )],
                    p.orange,
                    t,
                );
                return;
            };
            let state = if shader.enabled {
                badge(lang.pick("ENABLED", "已启用"), p.green, p.surface)
            } else {
                badge(lang.pick("DISABLED", "已禁用"), p.gold, p.surface)
            };
            let support = shader.support;
            let support_text = support
                .map(|support| support.summary(lang == Lang::Chinese))
                .unwrap_or_else(|| lang.pick("unknown", "未知").to_string());
            let version = app.settings.active_version.clone().unwrap_or_default();
            let loaders = app.shader_loaders;
            let path = app
                .game_dir
                .join("versions")
                .join(&version)
                .join("shaderpacks")
                .join(&shader.file);
            let title = shader.title.as_deref().unwrap_or(&shader.file);
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        theme::truncate_chars(title, inner.width.saturating_sub(2) as usize),
                        Style::default()
                            .fg(theme::mix(p.orange, p.text, 0.2))
                            .bg(p.surface)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("  ", Style::default().bg(p.surface)),
                    state,
                ]),
                Line::from(""),
                kv(
                    lang.pick("File", "文件"),
                    theme::one_line(&shader.file, 200),
                    p.text_dim,
                ),
                kv(lang.pick("Loaders", "加载器"), support_text, p.purple),
                kv(
                    lang.pick("Type", "类型"),
                    if shader.is_dir {
                        lang.pick("folder", "文件夹").to_string()
                    } else {
                        "zip".to_string()
                    },
                    p.purple,
                ),
                kv(
                    lang.pick("Size", "大小"),
                    theme::format_bytes(shader.size),
                    p.gold,
                ),
                kv(
                    lang.pick("Path", "路径"),
                    theme::truncate_chars(
                        &path.display().to_string(),
                        inner.width.saturating_sub(14) as usize,
                    ),
                    p.text_faint,
                ),
                Line::from(""),
            ];
            if let Some(support) = support {
                if support.iris && !loaders.iris {
                    lines.push(Line::from(vec![Span::styled(
                        lang.pick(
                            "Iris is not installed; install it from Mods browse (iris).",
                            "尚未安装 Iris；可在模组浏览中搜索 iris 安装。",
                        ),
                        Style::default().fg(p.gold).bg(p.surface),
                    )]));
                }
                if support.optifine && !loaders.optifine && !support.iris {
                    lines.push(Line::from(vec![Span::styled(
                        lang.pick(
                            "OptiFine is required; install it manually from optifine.net.",
                            "需要 OptiFine；请从 optifine.net 手动安装。",
                        ),
                        Style::default().fg(p.gold).bg(p.surface),
                    )]));
                }
                lines.push(Line::from(""));
            }
            push_content_hints(
                &mut lines,
                &[
                    ("space", lang.pick(" toggle", " 启停"), p.green),
                    ("d", lang.pick(" browse shaders", " 浏览光影"), p.cyan),
                    ("i", lang.pick(" import shader", " 导入光影"), p.cyan),
                    ("x", lang.pick(" delete shader", " 删除光影"), p.red),
                ],
            );
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: true })
                    .style(Style::default().bg(p.surface)),
                inner,
            );
        }
    }
}

fn push_content_hints(lines: &mut Vec<Line<'static>>, hints: &[(&str, &str, Color)]) {
    let p = theme::palette();
    for (key, text, color) in hints {
        lines.push(Line::from(vec![
            solid_badge(*key, *color),
            Span::styled(
                (*text).to_string(),
                Style::default().fg(p.text_dim).bg(p.surface),
            ),
        ]));
    }
}

// ── accounts ──────────────────────────────────────────────────────

fn accounts(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    if app.accounts.is_empty() {
        account_onboarding(frame, app, area, t);
        return;
    }
    let (left, right) = split_master_detail(area, 40);
    list_accounts(frame, app, left, t);
    account_detail(frame, app, right, t);
}

/// With no account there is no selection to inspect. Show one set of choices,
/// rather than a blank list and a second, contradictory "select an account".
fn account_onboarding(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let lang = app.lang();
    let p = theme::palette();
    let block = panel(
        lang.pick("ACCOUNTS · No accounts yet", "账号 · 还没有账号"),
        p.gold,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let has_instance = app.current_version().is_some();
    let choices = [
        (
            "m",
            "Microsoft",
            lang.pick(
                "Browser PKCE · i to set client ID",
                "浏览器 PKCE · 按 i 配置客户端 ID",
            ),
            p.cyan,
        ),
        (
            "a",
            lang.pick("Offline", "离线档案"),
            lang.pick(
                "Local play · not a verified identity",
                "本地游玩 · 不具备正版身份",
            ),
            p.gold,
        ),
        (
            "y",
            lang.pick("External", "外置账号"),
            if has_instance {
                lang.pick(
                    "Trusted provider · active instance only",
                    "仅绑定当前实例 · 核对提供方后登录",
                )
            } else {
                lang.pick(
                    "Select an instance first: 2 → v",
                    "先在 2 选择实例并按 v 设为当前",
                )
            },
            if has_instance { p.purple } else { p.text_dim },
        ),
    ];
    let spacious = inner.height >= 8;
    let mut lines = vec![];
    for (key, title, help, color) in choices {
        let y = inner.y + lines.len() as u16;
        if y < inner.bottom() {
            register_mouse(
                Rect {
                    x: inner.x,
                    y,
                    width: inner.width,
                    height: if inner.height >= 6 { 2 } else { 1 },
                },
                MouseAction::AccountKey(key.chars().next().unwrap()),
            );
        }
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {key} "),
                Style::default()
                    .fg(p.text)
                    .bg(p.surface_hi)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {title}"),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
        ]));
        if inner.height >= 6 {
            lines.push(Line::styled(
                format!(
                    "     {}",
                    theme::truncate_width(help, inner.width.saturating_sub(5) as usize)
                ),
                Style::default().fg(p.text_dim),
            ));
        }
        if spacious {
            lines.push(Line::from(""));
        }
    }
    if inner.height >= 11 {
        lines.push(Line::styled(
            lang.pick(
                "Never send a password or redirect URL in chat.",
                "不要把密码或手动回调发到聊天中。",
            ),
            Style::default().fg(p.gold),
        ));
    }
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(p.surface)),
        inner,
    );
}

fn list_accounts(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        format!("{} · {}", lang.pick("ACCOUNTS", "账号"), app.accounts.len()),
        p.gold,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let items: Vec<ListItem> = app
        .accounts
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let selection = index == app.account_sel;
            let bg = if selection {
                theme::mix(p.surface, p.gold, 0.15)
            } else {
                p.surface
            };
            let max = inner.width.saturating_sub(
                5 + theme::display_width(account_kind_label(lang, &row.kind)).max(5) as u16,
            ) as usize;
            let line = Line::from(vec![
                Span::styled(
                    if row.default { " ● " } else { " ○ " },
                    Style::default()
                        .fg(if row.default { p.green } else { p.text_faint })
                        .bg(bg),
                ),
                Span::styled(
                    theme::fit_width(&row.username, max),
                    Style::default()
                        .fg(p.text)
                        .bg(bg)
                        .add_modifier(if selection {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    format!(
                        " {}",
                        theme::pad_width(account_kind_label(lang, &row.kind), 5)
                    ),
                    Style::default()
                        .fg(if selection { p.gold } else { p.text_faint })
                        .bg(bg),
                ),
            ]);
            ListItem::new(line)
        })
        .collect();
    let list = List::new(items)
        .highlight_symbol("▌")
        .highlight_style(Style::default().bg(theme::mix(p.surface, p.gold, 0.15)))
        .style(Style::default().bg(p.surface));
    let visible = inner.height as usize;
    let offset = window_offset(app.account_sel, app.accounts.len(), visible);
    let mut state = ListState::default()
        .with_offset(offset)
        .with_selected(Some(app.account_sel));
    frame.render_stateful_widget(list, inner, &mut state);
    let count = visible.min(app.accounts.len().saturating_sub(offset));
    for slot in 0..count {
        register_mouse(
            Rect {
                x: inner.x,
                y: inner.y + slot as u16,
                width: inner.width,
                height: 1,
            },
            MouseAction::AccountsRow(offset + slot),
        );
    }
}

fn account_detail(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        format!(
            "{} · {}",
            lang.pick("ACCOUNT DETAIL", "账号详情"),
            theme::truncate_width(
                app.settings.active_version.as_deref().unwrap_or("—"),
                area.width.saturating_sub(21) as usize
            )
        ),
        p.gold,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(row) = app.selected_account() else {
        empty_state(
            frame,
            area,
            "◉",
            lang.pick("Select an account", "选择一个账号"),
            &[
                lang.pick("m  Microsoft · browser PKCE", "m  微软 · 浏览器 PKCE"),
                lang.pick("y  External · instance only", "y  外置 · 仅当前实例"),
                lang.pick("a  Offline · local play", "a  离线 · 本地游玩"),
            ],
            p.gold,
            t,
        );
        return;
    };
    let expiry = app.account_expiry_label(row);
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                theme::truncate_width(&row.username, inner.width.saturating_sub(14) as usize),
                Style::default()
                    .fg(theme::mix(p.gold, p.text, 0.2))
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ", Style::default().bg(p.surface)),
            badge(
                account_kind_label(lang, &row.kind),
                if row.kind == "msa" { p.cyan } else { p.green },
                p.surface,
            ),
            Span::styled(" ", Style::default().bg(p.surface)),
            if row.default {
                badge(lang.pick("DEFAULT", "默认"), p.gold, p.surface)
            } else {
                Span::styled("", Style::default().bg(p.surface))
            },
        ]),
        Line::from(""),
        kv("UUID", short_uuid(&row.uuid), p.text_faint),
        kv(
            lang.pick("Session", "会话"),
            if expiry.is_empty() {
                lang.pick("offline profile", "离线档案").into()
            } else {
                expiry
            },
            if row.expires_at.is_some_and(|value| value < now_f64()) {
                p.red
            } else {
                p.green
            },
        ),
        kv(
            lang.pick("Account slot", "账号标识"),
            theme::one_line(&row.key, 64),
            p.text_dim,
        ),
        Line::from(""),
    ];
    if row.kind == "msa" {
        lines.push(Line::from(vec![
            Span::styled("◆ ", Style::default().fg(p.cyan).bg(p.surface)),
            Span::styled(
                lang.pick(
                    "Microsoft access and refresh tokens live in the OS keychain.",
                    "Microsoft 访问/刷新令牌保存在操作系统钥匙串中。",
                ),
                Style::default().fg(p.text_dim).bg(p.surface),
            ),
        ]));
        lines.push(Line::from(vec![Span::styled(
            lang.pick(
                "   If no keychain is available, an opt-in encrypted local store is used.",
                "   若钥匙串不可用，将使用经确认后启用的本地加密存储。",
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]));
    } else if row.kind == "yggdrasil" {
        if let Some(server) = &row.provider {
            lines.push(Line::from(theme::truncate_width(
                server,
                inner.width as usize,
            )));
        }
        lines.push(Line::from(
            lang.pick("Instance only · not Microsoft", "仅限绑定实例，非微软账号"),
        ));
        lines.push(Line::from(
            lang.pick("Y: unbind active instance", "Y：解绑当前活跃实例"),
        ));
    } else {
        lines.push(Line::from(Span::styled(
            lang.pick(
                "Offline · no online-mode servers",
                "离线档案无法加入正版验证服",
            ),
            Style::default().fg(p.text_dim).bg(p.surface),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        solid_badge("y/Y", p.cyan),
        Span::raw(lang.pick(" bind/unbind  ", " 绑定/解绑  ")),
        solid_badge("d", p.gold),
        Span::styled(
            lang.pick(" default  ", " 设为默认  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("a", p.green),
        Span::styled(
            lang.pick(" offline  ", " 离线账号  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("m", p.cyan),
        Span::styled(
            lang.pick(" MS login  ", " 微软登录  "),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
        solid_badge("x", p.red),
        Span::styled(
            lang.pick(" logout", " 登出"),
            Style::default().fg(p.text_dim).bg(p.surface),
        ),
    ]));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
        inner,
    );
}

// ── tools & maintenance (screen 9) ───────────────────────────────

fn tools(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let (left, right) = split_master_detail(area, 38);
    tools_list(frame, app, left, t);
    tools_detail(frame, app, right, t);
}

fn tools_list(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        lang.pick("TOOLS & MAINTENANCE", "工具与维护"),
        p.gold,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let entries: [(&str, &str, &str, Color); TOOLS_COUNT] = [
        (
            "✦",
            lang.pick("Environment Doctor", "环境健康诊断"),
            "d",
            p.green,
        ),
        (
            "»",
            lang.pick("Mirror Speedtest", "下载镜像测速"),
            "t",
            p.cyan,
        ),
        (
            "⟳",
            lang.pick("Quick File Repair", "快速修复缺失文件"),
            "r",
            p.blue,
        ),
        (
            "◈",
            lang.pick("Deep SHA-1 Repair", "深度 SHA-1 校验修复"),
            "R",
            p.purple,
        ),
        (
            "▤",
            lang.pick("Prune Unused Cache", "扫描并清理冗余缓存"),
            "p",
            p.orange,
        ),
        (
            "!",
            lang.pick("Crash Report Analyzer", "崩溃日志智能诊断"),
            "c",
            p.red,
        ),
        (
            "◆",
            lang.pick("Install Java 21 (MC 1.20.5+)", "安装 Java 21 (1.20.5+)"),
            "",
            p.gold,
        ),
        (
            "◇",
            lang.pick(
                "Install Java 17 (MC 1.18–1.20.4)",
                "安装 Java 17 (1.18–1.20.4)",
            ),
            "",
            p.gold,
        ),
        (
            "◉",
            lang.pick("Server Ping & Bookmarks", "服务器测速与书签"),
            "S",
            p.lime,
        ),
        (
            "≡",
            lang.pick("Game Log Viewer", "实例游戏日志查看器"),
            "L",
            p.pink,
        ),
        (
            "◔",
            lang.pick("Disk Usage & Playtime", "磁盘占用与游玩统计"),
            "u",
            p.cyan,
        ),
    ];

    let items: Vec<ListItem> = entries
        .iter()
        .enumerate()
        .map(|(index, (icon, label, key, color))| {
            let selected = index == app.tools_cursor;
            let bg = if selected {
                theme::mix(p.surface, p.gold, 0.16)
            } else {
                p.surface
            };
            let key_len = if key.is_empty() { 0 } else { key.len() + 3 };
            let width = inner.width.saturating_sub(6 + key_len as u16) as usize;
            let mut spans = vec![
                Span::styled(
                    format!(" {icon} "),
                    Style::default()
                        .fg(if selected { *color } else { p.text_faint })
                        .bg(bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    theme::fit_width(label, width),
                    Style::default()
                        .fg(if selected { p.text } else { p.text_dim })
                        .bg(bg)
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ];
            if !key.is_empty() {
                spans.push(Span::styled(
                    format!(" {key} "),
                    Style::default().fg(p.text_dim).bg(p.surface_hi),
                ));
            }
            ListItem::new(Line::from(spans)).style(Style::default().bg(bg))
        })
        .collect();

    let list = List::new(items)
        .highlight_symbol("▌")
        .highlight_style(Style::default().bg(theme::mix(p.surface, p.gold, 0.16)))
        .style(Style::default().bg(p.surface));
    let visible = inner.height as usize;
    let offset = window_offset(app.tools_cursor, TOOLS_COUNT, visible);
    let mut state = ListState::default()
        .with_offset(offset)
        .with_selected(Some(app.tools_cursor));
    frame.render_stateful_widget(list, inner, &mut state);
    let count = visible.min(TOOLS_COUNT.saturating_sub(offset));
    for slot in 0..count {
        register_mouse(
            Rect {
                x: inner.x,
                y: inner.y + slot as u16,
                width: inner.width,
                height: 1,
            },
            MouseAction::ToolsRow(offset + slot),
        );
    }
}

fn tools_detail(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let title = match app.tools_cursor {
        0 => lang.pick("DOCTOR · ENVIRONMENT DIAGNOSTICS", "环境诊断 · DOCTOR"),
        1 => lang.pick("SPEEDTEST · MIRROR BENCHMARK", "镜像测速 · SPEEDTEST"),
        2 => lang.pick("REPAIR · QUICK INTEGRITY CHECK", "快速修复 · QUICK REPAIR"),
        3 => lang.pick("REPAIR · DEEP SHA-1 VERIFICATION", "深度修复 · DEEP SHA-1"),
        4 => lang.pick("PRUNE · UNUSED CACHE SCANNER", "缓存清理 · PRUNE"),
        5 => lang.pick("DIAGNOSE · CRASH REPORT ANALYZER", "崩溃分析 · DIAGNOSE"),
        6 => lang.pick("RUNTIME · INSTALL JAVA 21", "运行时 · 安装 Java 21"),
        7 => lang.pick("RUNTIME · INSTALL JAVA 17", "运行时 · 安装 Java 17"),
        8 => lang.pick("SERVERS · SLP PING & BOOKMARKS", "服务器 · SLP 测速与书签"),
        9 => lang.pick(
            "GAME LOGS · LATEST.LOG VIEWER",
            "游戏日志 · LATEST.LOG 查看器",
        ),
        _ => lang.pick(
            "STORAGE · DISK USAGE & PLAYTIME",
            "存储统计 · 磁盘占用与游玩时长",
        ),
    };
    let block = panel(title, p.gold, true, t, p.surface);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 16 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    match app.tools_cursor {
        0 => {
            if app.doctor_loading {
                lines.push(Line::from(vec![Span::styled(
                    format!(
                        " {} {}",
                        theme::spinner(app.frame),
                        lang.pick(
                            "Inspecting platform, memory, Java, accounts and network…",
                            "正在检查平台、内存、Java、账号与网络…"
                        )
                    ),
                    Style::default().fg(p.gold).bg(p.surface),
                )]));
            } else if let Some(report) = app.doctor_report.as_ref() {
                let fails = report.failures();
                let warns = report.warnings();
                lines.push(Line::from(vec![
                    badge(
                        if fails == 0 && warns == 0 {
                            lang.pick("ALL CLEAR", "全部正常").to_string()
                        } else if lang == Lang::Chinese {
                            format!("{fails} 错误 · {warns} 警告")
                        } else {
                            format!("{fails} fail · {warns} warn")
                        },
                        if fails > 0 {
                            p.red
                        } else if warns > 0 {
                            p.gold
                        } else {
                            p.green
                        },
                        p.surface,
                    ),
                    Span::styled(
                        lang.pick("   press Enter or d to re-run", "   按回车或 d 重新检测"),
                        Style::default().fg(p.text_faint).bg(p.surface),
                    ),
                ]));
                lines.push(Line::from(""));
                for check in &report.checks {
                    let (st_color, st_icon) = match check.status {
                        crate::maintenance::Status::Ok => (p.green, "✓"),
                        crate::maintenance::Status::Warn => (p.gold, "!"),
                        crate::maintenance::Status::Fail => (p.red, "✕"),
                        crate::maintenance::Status::Skip => (p.text_faint, "·"),
                    };
                    let detail_budget = inner.width.saturating_sub(24) as usize;
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!(" {st_icon} "),
                            Style::default()
                                .fg(st_color)
                                .bg(p.surface)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            theme::pad_width(&check.name, 19),
                            Style::default().fg(p.text).bg(p.surface),
                        ),
                        Span::styled(
                            theme::truncate_chars(&check.detail, detail_budget),
                            Style::default().fg(p.text_dim).bg(p.surface),
                        ),
                    ]));
                    if let Some(hint) = check.hint.as_deref() {
                        lines.push(Line::from(vec![Span::styled(
                            format!(
                                "     → {}",
                                theme::truncate_chars(hint, inner.width.saturating_sub(8) as usize)
                            ),
                            Style::default().fg(p.text_faint).bg(p.surface),
                        )]));
                    }
                }
            } else {
                lines.push(Line::from(vec![Span::styled(
                    lang.pick(
                        "Inspects platform, physical RAM, game directory write access, Java runtimes, installed instances, and network reachability.",
                        "检查系统平台、物理内存、游戏目录可写性、Java 运行时、已安装实例与网络连通性。",
                    ),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    solid_badge("enter / d", p.green),
                    Span::styled(
                        lang.pick(" Run Environment Doctor now", " 立即运行环境诊断"),
                        Style::default().fg(p.text).bg(p.surface),
                    ),
                ]));
                register_mouse(inner, MouseAction::ToolsRun);
            }
        }
        1 => {
            if app.speedtest_loading {
                lines.push(Line::from(vec![Span::styled(
                    format!(
                        " {} {}",
                        theme::spinner(app.frame),
                        lang.pick(
                            "Probing Mojang Official and BMCLAPI concurrently…",
                            "正在并发测速 Mojang 官方源与 BMCLAPI 镜像…"
                        )
                    ),
                    Style::default().fg(p.cyan).bg(p.surface),
                )]));
            } else if !app.speedtest_results.is_empty() {
                let rec = app.speedtest_recommended.as_deref().unwrap_or("auto");
                lines.push(Line::from(vec![
                    badge(
                        if lang == Lang::Chinese {
                            format!("推荐：{rec}")
                        } else {
                            format!("RECOMMENDED: {rec}")
                        },
                        p.green,
                        p.surface,
                    ),
                    Span::styled("  ", Style::default().bg(p.surface)),
                    solid_badge("a", p.cyan),
                    Span::styled(
                        lang.pick(" apply recommended  ", " 应用推荐源  "),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    ),
                    solid_badge("t", p.gold),
                    Span::styled(
                        lang.pick(" re-test", " 重新测速"),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    ),
                ]));
                lines.push(Line::from(""));
                let max_bps = app
                    .speedtest_results
                    .iter()
                    .map(|r| r.speed_bps)
                    .fold(1.0f64, f64::max);
                for result in &app.speedtest_results {
                    let ok = result.error.is_none() && result.latency_ms.is_some();
                    let color = if ok { p.cyan } else { p.red };
                    let status = if ok {
                        format!(
                            "{:>4} ms  ·  {}",
                            result.latency_ms.unwrap_or(0),
                            theme::format_speed(result.speed_bps)
                        )
                    } else {
                        result
                            .error
                            .clone()
                            .unwrap_or_else(|| lang.pick("unreachable", "不可达").into())
                    };
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!(" {} ", if ok { "●" } else { "✕" }),
                            Style::default().fg(color).bg(p.surface),
                        ),
                        Span::styled(
                            theme::pad_width(&result.name, 18),
                            Style::default()
                                .fg(p.text)
                                .bg(p.surface)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(status, Style::default().fg(color).bg(p.surface)),
                    ]));
                    if ok {
                        let ratio = (result.speed_bps / max_bps).clamp(0.05, 1.0);
                        let mut bar = vec![Span::styled("    ", Style::default().bg(p.surface))];
                        bar.extend(meter_spans(
                            ratio,
                            inner.width.saturating_sub(10).min(36) as usize,
                            color,
                            p.surface,
                        ));
                        lines.push(Line::from(bar));
                    }
                    lines.push(Line::from(""));
                }
                let health = crate::http::source_health_snapshot();
                if health.official_ok + health.official_err + health.bmcl_ok + health.bmcl_err > 0 {
                    lines.push(Line::from(vec![Span::styled(
                        format!(
                            " {}  Official: {} ok / {} err ({}){}  ·  BMCL: {} ok / {} err ({}){}",
                            lang.pick("Session telemetry:", "本次会话镜像健康："),
                            health.official_ok,
                            health.official_err,
                            theme::format_speed(health.official_bps),
                            if health.official_cooling {
                                " [cooldown]"
                            } else {
                                ""
                            },
                            health.bmcl_ok,
                            health.bmcl_err,
                            theme::format_speed(health.bmcl_bps),
                            if health.bmcl_cooling {
                                " [cooldown]"
                            } else {
                                ""
                            },
                        ),
                        Style::default().fg(p.text_faint).bg(p.surface),
                    )]));
                }
                register_mouse(
                    Rect {
                        x: inner.x,
                        y: inner.y,
                        width: inner.width,
                        height: 2,
                    },
                    MouseAction::ToolsApplyMirror,
                );
            } else {
                lines.push(Line::from(vec![Span::styled(
                    lang.pick(
                        "Concurrently benchmarks Mojang Official vs BMCLAPI mirror latency and throughput, then recommends the fastest source for your network.",
                        "并发测试 Mojang 官方与 BMCLAPI 镜像的延迟与下载吞吐量，并给出最适合当前网络的推荐下载源。",
                    ),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    solid_badge("enter / t", p.cyan),
                    Span::styled(
                        lang.pick(" Run Mirror Speedtest now", " 立即开始镜像测速"),
                        Style::default().fg(p.text).bg(p.surface),
                    ),
                ]));
                register_mouse(inner, MouseAction::ToolsRun);
            }
        }
        2 | 3 => {
            let deep = app.tools_cursor == 3;
            lines.push(Line::from(vec![Span::styled(
                if deep {
                    lang.pick(
                        "Re-computes SHA-1 checksums for every client jar, library, and asset object across all installed instances and atomically repairs any corrupted file.",
                        "对所有已安装实例的客户端 JAR、库文件与资源对象重新计算 SHA-1 校验和，并自动原子替换损坏文件。",
                    )
                } else {
                    lang.pick(
                        "Checks all installed instances for missing client jars, libraries, or assets and downloads only what is missing.",
                        "快速扫描所有已安装实例缺失的客户端、库与资源文件，仅补全缺失部分。",
                    )
                },
                Style::default().fg(p.text_dim).bg(p.surface),
            )]));
            lines.push(Line::from(""));
            lines.push(kv(
                lang.pick("Instances", "已安装实例"),
                format!("{}", app.versions.len()),
                p.cyan,
            ));
            lines.push(kv(
                lang.pick("Download mode", "下载引擎"),
                format!(
                    "{}t · {} · {}",
                    app.settings.threads,
                    app.settings.source,
                    if app.settings.chunked_download {
                        lang.pick("chunked Range ON", "分片并发加速开启")
                    } else {
                        lang.pick("standard", "标准单流")
                    }
                ),
                p.green,
            ));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                solid_badge("enter", if deep { p.purple } else { p.blue }),
                Span::styled(
                    if deep {
                        lang.pick(" Start Deep SHA-1 Repair", " 开始深度 SHA-1 修复")
                    } else {
                        lang.pick(" Start Quick Repair", " 开始快速修复")
                    },
                    Style::default().fg(p.text).bg(p.surface),
                ),
            ]));
            register_mouse(inner, MouseAction::ToolsRun);
        }
        4 => {
            if app.prune_loading {
                lines.push(Line::from(vec![Span::styled(
                    format!(
                        " {} {}",
                        theme::spinner(app.frame),
                        lang.pick(
                            "Scanning libraries/ and assets/objects/…",
                            "正在扫描 libraries/ 和 assets/objects/…"
                        )
                    ),
                    Style::default().fg(p.orange).bg(p.surface),
                )]));
            } else if let Some(plan) = app.prune_plan.as_ref() {
                if !plan.unreadable.is_empty() {
                    lines.push(Line::from(vec![
                        badge(lang.pick("BLOCKED", "已阻止"), p.red, p.surface),
                        Span::styled(
                            lang.pick(
                                " Some instance JSONs could not be parsed; pruning refused for safety.",
                                " 存在无法解析的实例 JSON，为安全起见已拒绝清理。",
                            ),
                            Style::default().fg(p.red).bg(p.surface),
                        ),
                    ]));
                } else if plan.is_empty() {
                    lines.push(Line::from(vec![
                        badge(lang.pick("CLEAN", "已干净"), p.green, p.surface),
                        Span::styled(
                            lang.pick(
                                " No unused libraries or asset objects found.",
                                " 未发现冗余的库或资源对象。",
                            ),
                            Style::default().fg(p.text_dim).bg(p.surface),
                        ),
                    ]));
                } else {
                    lines.push(kv(
                        lang.pick("Unused libs", "冗余库文件"),
                        format!("{}", plan.libraries.len()),
                        p.orange,
                    ));
                    lines.push(kv(
                        lang.pick("Unused assets", "冗余资源对象"),
                        format!("{}", plan.assets.len()),
                        p.orange,
                    ));
                    lines.push(kv(
                        lang.pick("Reclaimable", "预计释放空间"),
                        theme::format_bytes(plan.bytes),
                        p.green,
                    ));
                    lines.push(Line::from(""));
                    lines.push(Line::from(vec![
                        solid_badge("y / enter", p.red),
                        Span::styled(
                            lang.pick(" Confirm & prune unused cache", " 确认清理冗余缓存"),
                            Style::default().fg(p.text).bg(p.surface),
                        ),
                    ]));
                    register_mouse(inner, MouseAction::ToolsApplyPrune);
                }
            } else {
                lines.push(Line::from(vec![Span::styled(
                    lang.pick(
                        "Finds cached libraries and asset objects no longer referenced by any installed version. Safe read-only preview before deletion.",
                        "查找不再被任何已安装版本引用的库和资源对象。删除前先进行只读预览，安全可靠。",
                    ),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    solid_badge("enter / p", p.orange),
                    Span::styled(
                        lang.pick(" Scan unused cache now", " 立即扫描可清理缓存"),
                        Style::default().fg(p.text).bg(p.surface),
                    ),
                ]));
                register_mouse(inner, MouseAction::ToolsRun);
            }
        }
        5 => {
            if let Some(diag) = app.last_diagnosis.as_ref() {
                lines.push(kv(
                    lang.pick("Source", "日志来源"),
                    diag.source.clone(),
                    p.cyan,
                ));
                lines.push(Line::from(""));
                if diag.findings.is_empty() {
                    lines.push(Line::from(vec![
                        badge(
                            lang.pick("NO KNOWN CRASH", "未匹配已知崩溃"),
                            p.green,
                            p.surface,
                        ),
                        Span::styled(
                            lang.pick(
                                " Check the Activity log for raw output.",
                                " 可在活动日志中查看原始输出。",
                            ),
                            Style::default().fg(p.text_dim).bg(p.surface),
                        ),
                    ]));
                } else {
                    for finding in &diag.findings {
                        let color = match finding.severity {
                            crate::diagnose::Severity::Error => p.red,
                            crate::diagnose::Severity::Warn => p.gold,
                            crate::diagnose::Severity::Info => p.cyan,
                        };
                        lines.push(Line::from(vec![
                            badge(finding.severity.label(), color, p.surface),
                            Span::styled(" ", Style::default().bg(p.surface)),
                            Span::styled(
                                finding.title_localized(lang == Lang::Chinese).to_string(),
                                Style::default()
                                    .fg(p.text)
                                    .bg(p.surface)
                                    .add_modifier(Modifier::BOLD),
                            ),
                        ]));
                        if !finding.hint.is_empty() {
                            lines.push(Line::from(vec![Span::styled(
                                format!("  → {}", finding.hint_localized(lang == Lang::Chinese)),
                                Style::default().fg(p.text_dim).bg(p.surface),
                            )]));
                        }
                        lines.push(Line::from(""));
                    }
                }
            } else {
                lines.push(Line::from(vec![Span::styled(
                    lang.pick(
                        "Inspects the active instance's newest crash report or logs/latest.log for OutOfMemoryError, Java mismatch, Mixin conflicts, and GPU issues.",
                        "分析当前活跃实例最新的崩溃报告或 logs/latest.log，自动识别 OOM、Java 版本不匹配、Mixin 冲突与显卡驱动问题。",
                    ),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    solid_badge("enter / c", p.red),
                    Span::styled(
                        lang.pick(" Analyze active instance logs", " 立即分析当前实例崩溃日志"),
                        Style::default().fg(p.text).bg(p.surface),
                    ),
                ]));
                register_mouse(inner, MouseAction::ToolsRun);
            }
        }
        6 | 7 => {
            let major = if app.tools_cursor == 6 { 21 } else { 17 };
            lines.push(Line::from(vec![Span::styled(
                if major == 21 {
                    lang.pick(
                        "Downloads Mojang's official Java 21 runtime privately into <game_dir>/java/ using parallel batch downloads with SHA-1 verification. Required for Minecraft 1.20.5+.",
                        "使用并行分批引擎与 SHA-1 校验，将 Mojang 官方 Java 21 私有下载至 <游戏目录>/java/。适用于 Minecraft 1.20.5 及以上。",
                    )
                } else {
                    lang.pick(
                        "Downloads Mojang's official Java 17 runtime privately into <game_dir>/java/. Required for Minecraft 1.18 – 1.20.4.",
                        "将 Mojang 官方 Java 17 私有下载至 <游戏目录>/java/。适用于 Minecraft 1.18 – 1.20.4。",
                    )
                },
                Style::default().fg(p.text_dim).bg(p.surface),
            )]));
            lines.push(Line::from(""));
            lines.push(kv(
                lang.pick("Current Java", "当前检测"),
                match app.java_major {
                    Some(m) => format!("Java {m}"),
                    None => lang.pick("not found", "未检测到").into(),
                },
                p.green,
            ));
            lines.push(kv(
                lang.pick("Install dir", "安装路径"),
                theme::truncate_chars(
                    &app.game_dir.join("java").display().to_string(),
                    inner.width.saturating_sub(15) as usize,
                ),
                p.text_faint,
            ));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                solid_badge("enter", p.gold),
                Span::styled(
                    if lang == Lang::Chinese {
                        format!(" 下载并安装 Java {major}")
                    } else {
                        format!(" Download & Install Java {major}")
                    },
                    Style::default().fg(p.text).bg(p.surface),
                ),
            ]));
            register_mouse(inner, MouseAction::ToolsRun);
        }
        8 => {
            // Server Ping & Bookmarks
            let ping_all_txt = lang.pick(" ping all  ", " 全部测速  ");
            let ping_host_txt = lang.pick(" ping host  ", " 临时测速  ");
            let bookmark_txt = lang.pick(" bookmark", " 添加书签");
            lines.push(Line::from(vec![
                solid_badge("enter/S", p.lime),
                Span::styled(ping_all_txt, Style::default().fg(p.text_dim).bg(p.surface)),
                solid_badge("P", p.cyan),
                Span::styled(ping_host_txt, Style::default().fg(p.text_dim).bg(p.surface)),
                solid_badge("+", p.green),
                Span::styled(bookmark_txt, Style::default().fg(p.text_dim).bg(p.surface)),
            ]));
            let w_all = (9 + theme::display_width(ping_all_txt)) as u16;
            let w_host = (3 + theme::display_width(ping_host_txt)) as u16;
            let w_add = (3 + theme::display_width(bookmark_txt)) as u16;
            register_mouse(
                Rect {
                    x: inner.x,
                    y: inner.y,
                    width: w_all.min(inner.width),
                    height: 1,
                },
                MouseAction::ToolsRun,
            );
            if w_all < inner.width {
                register_mouse(
                    Rect {
                        x: inner.x + w_all,
                        y: inner.y,
                        width: w_host.min(inner.width.saturating_sub(w_all)),
                        height: 1,
                    },
                    MouseAction::ToolsPingInput,
                );
            }
            if w_all + w_host < inner.width {
                register_mouse(
                    Rect {
                        x: inner.x + w_all + w_host,
                        y: inner.y,
                        width: w_add.min(inner.width.saturating_sub(w_all + w_host)),
                        height: 1,
                    },
                    MouseAction::ToolsAddServer,
                );
            }
            lines.push(Line::from(""));
            if app.server_ping_loading {
                lines.push(Line::from(vec![Span::styled(
                    format!(
                        " {} {}",
                        theme::spinner(app.frame),
                        lang.pick(
                            "Probing Minecraft servers via SLP concurrently…",
                            "正在通过 SLP 协议并发探测服务器状态…"
                        )
                    ),
                    Style::default().fg(p.lime).bg(p.surface),
                )]));
            } else if app.server_pings.is_empty() {
                lines.push(Line::from(vec![Span::styled(
                    lang.pick(
                        "Reads launcher bookmarks, instance auto-join servers, and servers.dat (NBT) then pings all of them concurrently.",
                        "聚合启动器书签、实例自动进服地址及 servers.dat (NBT) 并并发探测在线人数、版本、MOTD 与延迟。",
                    ),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
                lines.push(Line::from(""));
                lines.push(Line::from(vec![Span::styled(
                    lang.pick(
                        "Press Enter/S to scan saved servers, + to save a bookmark, or P to ping any host:port.",
                        "按回车/S 扫描已保存服务器，按 + 添加书签，或按 P 临时探测任意 host:port。",
                    ),
                    Style::default().fg(p.text_faint).bg(p.surface),
                )]));
                register_mouse(inner, MouseAction::ToolsRun);
            } else {
                let row_w = inner.width as usize;
                let max_rows = inner.height.saturating_sub(5) as usize / 2;
                let visible_rows = max_rows.max(1);
                let start = window_offset(app.server_sel, app.server_pings.len(), visible_rows);
                for (slot, entry) in app
                    .server_pings
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take(visible_rows)
                {
                    let selected = slot == app.server_sel;
                    let row_bg = if selected {
                        theme::mix(p.surface, p.lime, 0.14)
                    } else {
                        p.surface
                    };
                    let (dot_color, ping_text, players_text, detail_text) =
                        if let Some(status) = &entry.status {
                            let lat_color = if status.latency_ms <= 80 {
                                p.green
                            } else if status.latency_ms <= 180 {
                                p.gold
                            } else {
                                p.orange
                            };
                            let motd = theme::one_line(&status.motd, 80);
                            (
                                lat_color,
                                format!("{:>4}ms", status.latency_ms),
                                format!("{}/{}", status.players_online, status.players_max),
                                if motd.is_empty() {
                                    status.version_name.clone()
                                } else {
                                    format!("{} · {motd}", status.version_name)
                                },
                            )
                        } else {
                            (
                                p.red,
                                lang.pick("DOWN", "离线").to_string(),
                                String::new(),
                                entry
                                    .error
                                    .clone()
                                    .unwrap_or_else(|| lang.pick("unreachable", "不可达").into()),
                            )
                        };
                    let name_budget = row_w.saturating_sub(26).max(12);
                    lines.push(Line::from(vec![
                        Span::styled(
                            if selected { "▌● " } else { " ● " },
                            Style::default()
                                .fg(dot_color)
                                .bg(row_bg)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            theme::fit_width(&entry.name, name_budget),
                            Style::default()
                                .fg(p.text)
                                .bg(row_bg)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!(" {:>6}", ping_text),
                            Style::default()
                                .fg(dot_color)
                                .bg(row_bg)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("  {:>9}", players_text),
                            Style::default().fg(p.cyan).bg(row_bg),
                        ),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("   ", Style::default().bg(row_bg)),
                        Span::styled(
                            theme::truncate_width(
                                &format!("{} [{}] · {detail_text}", entry.address, entry.source),
                                row_w.saturating_sub(4),
                            ),
                            Style::default().fg(p.text_faint).bg(row_bg),
                        ),
                    ]));
                    let row_y = inner.y + 2 + ((slot - start) * 2) as u16;
                    if row_y + 1 < inner.y + inner.height {
                        register_mouse(
                            Rect {
                                x: inner.x,
                                y: row_y,
                                width: inner.width,
                                height: 2,
                            },
                            MouseAction::ToolsServerRow(slot),
                        );
                    }
                }
                lines.push(Line::from(""));
                let footer_y = inner.y + lines.len() as u16;
                lines.push(Line::from(vec![
                    solid_badge("←/→", p.text_dim),
                    Span::styled(
                        lang.pick(" select  ", " 选择  "),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    ),
                    solid_badge("s", p.cyan),
                    Span::styled(
                        lang.pick(" set auto-join  ", " 设为自动进服  "),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    ),
                    solid_badge("x", p.red),
                    Span::styled(
                        lang.pick(" remove", " 删除书签"),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    ),
                ]));
                if footer_y < inner.y + inner.height {
                    register_mouse(
                        Rect {
                            x: inner.x,
                            y: footer_y,
                            width: inner.width,
                            height: 1,
                        },
                        MouseAction::ToolsSetServer,
                    );
                }
            }
        }
        9 => {
            // Game Log Viewer
            let err_label = if app.game_log_errors_only {
                lang.pick("ERRORS ONLY", "仅错误/警告")
            } else {
                lang.pick("ALL LINES", "全部日志")
            };
            let mut header = vec![
                solid_badge("enter/r", p.pink),
                Span::styled(
                    lang.pick(" reload  ", " 刷新  "),
                    Style::default().fg(p.text_dim).bg(p.surface),
                ),
                solid_badge(
                    "e",
                    if app.game_log_errors_only {
                        p.red
                    } else {
                        p.gold
                    },
                ),
                Span::styled(
                    format!(" {err_label}  "),
                    Style::default().fg(p.text_dim).bg(p.surface),
                ),
                solid_badge("←/→", p.text_dim),
                Span::styled(
                    lang.pick(" scroll", " 翻页"),
                    Style::default().fg(p.text_dim).bg(p.surface),
                ),
            ];
            if let Some(snap) = app.game_log.as_ref() {
                let fname = snap
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| snap.path.display().to_string());
                header.push(Span::styled(
                    format!(
                        "  ·  {} ({}E/{}W)",
                        theme::truncate_width(&fname, 20),
                        snap.error_count,
                        snap.warn_count
                    ),
                    Style::default().fg(p.text_faint).bg(p.surface),
                ));
            }
            lines.push(Line::from(header));
            register_mouse(
                Rect {
                    x: inner.x,
                    y: inner.y,
                    width: inner.width,
                    height: 1,
                },
                MouseAction::ToolsToggleLogErrors,
            );
            lines.push(Line::from(""));
            if app.game_log_loading {
                lines.push(Line::from(vec![Span::styled(
                    format!(
                        " {} {}",
                        theme::spinner(app.frame),
                        lang.pick("Reading instance log…", "正在读取实例日志文件…")
                    ),
                    Style::default().fg(p.pink).bg(p.surface),
                )]));
            } else if let Some(snap) = app.game_log.as_ref() {
                if snap.lines.is_empty() {
                    lines.push(Line::from(vec![Span::styled(
                        lang.pick(
                            "No matching lines in this log file.",
                            "当前日志中没有匹配的记录。",
                        ),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    )]));
                } else {
                    let avail = inner.height.saturating_sub(3) as usize;
                    let max_start = snap.lines.len().saturating_sub(avail);
                    let start = app.game_log_scroll.min(max_start);
                    let width = inner.width.saturating_sub(1) as usize;
                    for raw in snap.lines.iter().skip(start).take(avail) {
                        let color = if crate::diagnose::is_error_log_line(raw) {
                            p.red
                        } else if crate::diagnose::is_warn_log_line(raw) {
                            p.gold
                        } else {
                            p.text_dim
                        };
                        lines.push(Line::from(vec![Span::styled(
                            theme::truncate_width(&theme::one_line(raw, width + 8), width),
                            Style::default().fg(color).bg(p.surface),
                        )]));
                    }
                    if inner.height >= 4 {
                        lines.push(Line::from(vec![Span::styled(
                            format!(
                                " {}–{} / {} {}",
                                start + 1,
                                (start + avail).min(snap.lines.len()),
                                snap.lines.len(),
                                lang.pick("lines", "行")
                            ),
                            Style::default().fg(p.text_faint).bg(p.surface),
                        )]));
                    }
                }
            } else {
                lines.push(Line::from(vec![Span::styled(
                    lang.pick(
                        "Inspects the active instance's logs/latest.log or newest crash report directly inside the terminal with error highlighting.",
                        "直接在终端内查看当前活跃实例的 logs/latest.log 或最新崩溃报告，自动高亮错误与警告行。",
                    ),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    solid_badge("enter / L", p.pink),
                    Span::styled(
                        lang.pick(" Load active instance log", " 加载当前实例游戏日志"),
                        Style::default().fg(p.text).bg(p.surface),
                    ),
                ]));
                register_mouse(
                    Rect {
                        x: inner.x,
                        y: inner.y + 2,
                        width: inner.width,
                        height: inner.height.saturating_sub(2),
                    },
                    MouseAction::ToolsRun,
                );
            }
        }
        10 => {
            // Disk Usage & Playtime Stats
            if app.disk_stats_loading {
                lines.push(Line::from(vec![Span::styled(
                    format!(
                        " {} {}",
                        theme::spinner(app.frame),
                        lang.pick(
                            "Calculating storage and playtime breakdown…",
                            "正在并行计算工作区存储与游玩统计…"
                        )
                    ),
                    Style::default().fg(p.cyan).bg(p.surface),
                )]));
            } else if let Some(stats) = app.disk_stats.as_ref() {
                lines.push(Line::from(vec![
                    badge(theme::format_bytes(stats.total_bytes), p.cyan, p.surface),
                    Span::styled("  ", Style::default().bg(p.surface)),
                    badge(
                        format!(
                            "{} · {} {}",
                            theme::format_playtime(
                                stats.total_play_time_secs,
                                lang == Lang::Chinese
                            ),
                            stats.total_launches,
                            lang.pick("launches", "次启动")
                        ),
                        p.green,
                        p.surface,
                    ),
                    Span::styled("  ", Style::default().bg(p.surface)),
                    solid_badge("u", p.gold),
                    Span::styled(
                        lang.pick(" rescan", " 重新扫描"),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    ),
                ]));
                lines.push(Line::from(""));
                let buckets = [
                    (
                        lang.pick("Versions", "实例版本"),
                        stats.versions_bytes,
                        p.cyan,
                    ),
                    (lang.pick("Assets", "游戏资源"), stats.assets_bytes, p.green),
                    (
                        lang.pick("Libraries", "依赖库"),
                        stats.libraries_bytes,
                        p.purple,
                    ),
                    (lang.pick("Java", "Java 运行时"), stats.java_bytes, p.gold),
                    (
                        lang.pick("Backups", "备份归档"),
                        stats.backups_bytes,
                        p.blue,
                    ),
                    (
                        lang.pick("Modpacks", "整合包缓存"),
                        stats.modpacks_bytes,
                        p.orange,
                    ),
                ];
                let denom = stats.total_bytes.max(1) as f64;
                let bar_w = inner.width.saturating_sub(28).clamp(6, 26) as usize;
                for (label, bytes, color) in buckets {
                    if bytes == 0 && label != lang.pick("Versions", "实例版本") {
                        continue;
                    }
                    let ratio = (bytes as f64 / denom).clamp(0.0, 1.0);
                    let mut spans = vec![
                        Span::styled(" ", Style::default().bg(p.surface)),
                        Span::styled(
                            theme::fit_width(label, 12),
                            Style::default().fg(p.text_dim).bg(p.surface),
                        ),
                    ];
                    spans.extend(meter_spans(ratio, bar_w, color, p.surface));
                    spans.push(Span::styled(
                        format!("  {:>9}", theme::format_bytes(bytes)),
                        Style::default().fg(p.text).bg(p.surface),
                    ));
                    lines.push(Line::from(spans));
                }
                if !stats.instances.is_empty() {
                    lines.push(Line::from(""));
                    lines.push(Line::from(vec![Span::styled(
                        lang.pick(" TOP INSTANCES BY SIZE", " 占用最高的实例"),
                        Style::default()
                            .fg(p.text_faint)
                            .bg(p.surface)
                            .add_modifier(Modifier::BOLD),
                    )]));
                    let id_w = inner.width.saturating_sub(26).max(10) as usize;
                    for row in stats.instances.iter().take(6) {
                        lines.push(Line::from(vec![
                            Span::styled(" ◆ ", Style::default().fg(p.cyan).bg(p.surface)),
                            Span::styled(
                                theme::fit_width(&row.id, id_w),
                                Style::default().fg(p.text).bg(p.surface),
                            ),
                            Span::styled(
                                format!("{:>9}", theme::format_bytes(row.total_bytes)),
                                Style::default().fg(p.gold).bg(p.surface),
                            ),
                            Span::styled(
                                format!(
                                    "  {:>9}",
                                    theme::format_playtime(
                                        row.play_time_secs,
                                        lang == Lang::Chinese
                                    )
                                ),
                                Style::default().fg(p.text_faint).bg(p.surface),
                            ),
                        ]));
                    }
                }
                register_mouse(
                    Rect {
                        x: inner.x,
                        y: inner.y,
                        width: inner.width,
                        height: 2,
                    },
                    MouseAction::ToolsRun,
                );
            } else {
                lines.push(Line::from(vec![Span::styled(
                    lang.pick(
                        "Concurrently computes storage usage across versions, assets, libraries, private Java runtimes, backups, and total playtime.",
                        "并行统计实例、游戏资源、依赖库、私有 Java、备份归档的磁盘占用与累计游玩时长。",
                    ),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    solid_badge("enter / u", p.cyan),
                    Span::styled(
                        lang.pick(" Scan workspace disk usage", " 立即扫描磁盘占用"),
                        Style::default().fg(p.text).bg(p.surface),
                    ),
                ]));
                register_mouse(inner, MouseAction::ToolsRun);
            }
        }
        _ => {}
    }

    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
        inner,
    );
}

// ── about ─────────────────────────────────────────────────────────

fn about_field(label: &str, value: &str, color: Color) -> Line<'static> {
    let p = theme::palette();
    Line::from(vec![
        Span::styled(
            format!("  {:<10}", label),
            Style::default().fg(p.text_faint).bg(p.surface),
        ),
        Span::styled(value.to_string(), Style::default().fg(color).bg(p.surface)),
    ])
}

fn about(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        format!("{} · Hot-RS-Launcher", lang.pick("ABOUT", "关于")),
        p.lime,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width < 16 {
        return;
    }

    let dim = |text: &str| {
        Span::styled(
            text.to_string(),
            Style::default().fg(p.text_dim).bg(p.surface),
        )
    };
    let note = |text: &str| {
        Span::styled(
            text.to_string(),
            Style::default().fg(p.text_faint).bg(p.surface),
        )
    };

    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  ◆ ",
                Style::default()
                    .fg(p.lime)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "Hot-RS-Launcher",
                Style::default()
                    .fg(p.text)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   v{}", env!("CARGO_PKG_VERSION")),
                Style::default().fg(p.text_faint).bg(p.surface),
            ),
            Span::styled("  ", Style::default().bg(p.surface)),
            badge("CLI-ONLY", p.green, p.surface),
        ]),
        Line::from(vec![
            Span::raw("    "),
            dim(lang.pick(
                "A Rust CLI-ONLY Minecraft launcher: MSA & offline auth, Fabric/Quilt/Forge/NeoForge,",
                "Rust 编写的纯终端 CLI-ONLY Minecraft 启动器：微软 / 离线账号、Fabric/Quilt/Forge/NeoForge、",
            )),
        ]),
        Line::from(vec![
            Span::raw("    "),
            dim(lang.pick(
                "segmented Range download engine, Modrinth discovery, per-instance config & modern TUI.",
                "分片并行下载引擎、Modrinth 生态、实例独立配置与现代化终端界面。",
            )),
        ]),
        Line::from(""),
        about_field("AUTHOR", "Hotsteel2901", p.text),
        about_field("GITHUB", "github.com/Hotsteel2901/mc_rs_cli_launcher", p.cyan),
        about_field("CODEBERG", "codeberg.org/hotsteel/mc_rs_cli_launcher", p.purple),
        about_field("LICENSE", "GPL-3.0-only", p.gold),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            note(lang.pick(
                "Both repositories use the same name: mc_rs_cli_launcher.",
                "两个托管平台上的仓库同名：mc_rs_cli_launcher。",
            )),
        ]),
        Line::from(vec![
            Span::raw("  "),
            note(lang.pick(
                "Issues and pull requests are welcome on either host.",
                "欢迎在任一平台提交 issue 或 PR。",
            )),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            note(lang.pick(
                "Built with Rust · ratatui · ureq · clap. Not affiliated with Mojang or Microsoft.",
                "使用 Rust · ratatui · ureq · clap 构建。与 Mojang / Microsoft 无隶属关系。",
            )),
        ]),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().bg(p.surface))
            .wrap(Wrap { trim: false }),
        inner,
    );
}

// ── settings ──────────────────────────────────────────────────────

fn settings(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let area = instance_actions(frame, app, area);
    if area.width < 84 {
        settings_fields(frame, app, area, t);
        return;
    }
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(55),
            Constraint::Length(1),
            Constraint::Percentage(44),
        ])
        .split(area);
    settings_fields(frame, app, columns[0], t);
    settings_preview(frame, app, columns[2], t);
}

fn settings_fields(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        lang.pick("GLOBAL PREFERENCES", "全局偏好设置"),
        p.blue,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 6 {
        return;
    }
    let labels = App::settings_labels(lang);
    let descriptions = [
        lang.pick(
            "Switch the TUI language. Applies immediately.",
            "切换 TUI 界面语言，立即生效。",
        ),
        lang.pick(
            "Java heap passed as -Xmx. 512 MB steps · press a for auto-recommended RAM.",
            "以 -Xmx 传给 Java 的堆内存，512 MB 步进 · 按 a 一键应用本机推荐内存。",
        ),
        lang.pick(
            "Game window width. Auto lets Minecraft choose.",
            "游戏窗口宽度。自动交给 Minecraft 决定。",
        ),
        lang.pick(
            "Game window height. Auto lets Minecraft choose.",
            "游戏窗口高度。自动交给 Minecraft 决定。",
        ),
        lang.pick(
            "Parallel download workers with AIMD adaptive throttling.",
            "并行下载工作线程数（带 AIMD 自适应限流）。",
        ),
        lang.pick(
            "Auto prefers BMCLAPI for assets and adapts via mirror health tracking.",
            "自动模式下按镜像健康度自适应路由，异常自动熔断切换。",
        ),
        lang.pick(
            "Enter to pick a detected runtime or type a path.",
            "回车选择已检测的运行时，或手动输入路径。",
        ),
        lang.pick(
            "Extra JVM flags such as -XX:+UseStringDeduplication.",
            "额外的 JVM 参数，例如 -XX:+UseStringDeduplication。",
        ),
        lang.pick(
            "GC preset; zgc needs Java 21 for generational mode.",
            "垃圾回收器预设；ZGC 的分代模式需要 Java 21。",
        ),
        lang.pick(
            "Turn off decorative motion for lower CPU/SSH bandwidth use.",
            "关闭装饰动效以降低 CPU 与 SSH 带宽占用。",
        ),
        lang.pick(
            "Show the short animated intro on start (skipped in Expert mode).",
            "启动时显示短暂开场动画（专家模式下自动跳过）。",
        ),
        app.ux_mode().description(lang),
        lang.pick(
            "Color theme: Emerald, Catppuccin, Tokyo Night, Nord, or Classic.",
            "配色主题：翡翠深灰、Catppuccin、Tokyo Night、北欧冰蓝或经典暗色。",
        ),
        lang.pick(
            "Start Minecraft in fullscreen mode by default.",
            "默认以全屏模式启动 Minecraft。",
        ),
        lang.pick(
            "Global download bandwidth limit shared across all workers.",
            "全局下载限速，在所有下载并发线程间平滑共享。",
        ),
        lang.pick(
            "Split large files (>= 4 MiB) into parallel HTTP Range chunks with inline SHA-1.",
            "对大文件（>= 4 MiB）启用多线程 HTTP Range 分片并发下载并流式校验 SHA-1。",
        ),
    ];

    let field_rows = (inner.height as usize).saturating_sub(5).min(labels.len());
    let selected = app.settings_cursor.min(labels.len() - 1);
    let start = selected.saturating_sub(field_rows.saturating_sub(1));
    for (slot, index) in (start..labels.len()).take(field_rows).enumerate() {
        let y = inner.y + slot as u16;
        let row = Rect {
            x: inner.x,
            y,
            width: inner.width,
            height: 1,
        };
        let active = index == selected;
        let bg = if active {
            theme::mix(p.surface, p.blue, 0.18)
        } else {
            p.surface
        };
        frame.render_widget(Block::default().style(Style::default().bg(bg)), row);
        let value = settings_value(app, index);
        let label_width = 20.min(inner.width as usize / 2);
        let spans = vec![
            Span::styled(
                if active { "▌ " } else { "  " },
                Style::default()
                    .fg(if active { p.blue } else { p.surface })
                    .bg(bg),
            ),
            Span::styled(
                theme::pad_width(
                    &theme::truncate_chars(labels[index], label_width),
                    label_width,
                ),
                Style::default()
                    .fg(if active { p.text } else { p.text_dim })
                    .bg(bg)
                    .add_modifier(if active {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ),
            Span::styled(
                if active { "‹ " } else { "  " },
                Style::default().fg(p.text_faint).bg(bg),
            ),
            Span::styled(
                value,
                Style::default()
                    .fg(if active {
                        theme::mix(p.blue, p.text, 0.25)
                    } else {
                        p.text_dim
                    })
                    .bg(bg)
                    .add_modifier(if active {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ),
            Span::styled(
                if active { " ›" } else { "" },
                Style::default().fg(p.text_faint).bg(bg),
            ),
        ];
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
            row,
        );
        register_mouse(row, MouseAction::SettingsRow(index));
        let value_x = (2 + label_width + 2) as u16;
        let value_width = inner.width.saturating_sub(value_x);
        let half = value_width / 2;
        register_mouse(
            Rect {
                x: inner.x.saturating_add(value_x),
                y,
                width: half,
                height: 1,
            },
            MouseAction::SettingsDecrease(index),
        );
        register_mouse(
            Rect {
                x: inner.x.saturating_add(value_x).saturating_add(half),
                y,
                width: value_width.saturating_sub(half),
                height: 1,
            },
            MouseAction::SettingsIncrease(index),
        );
    }

    let help_y = inner.y + field_rows as u16 + 1;
    if help_y + 2 < inner.y + inner.height {
        let help = Rect {
            x: inner.x,
            y: help_y,
            width: inner.width,
            height: 3.min((inner.y + inner.height).saturating_sub(help_y)),
        };
        let saved = app
            .settings_saved_at
            .map(|at| {
                if at.elapsed().as_secs() < 2 {
                    lang.pick("saved now", "刚刚保存").to_string()
                } else if lang == Lang::Chinese {
                    format!("{} 前保存", theme::format_duration(at.elapsed()))
                } else {
                    format!("saved {} ago", theme::format_duration(at.elapsed()))
                }
            })
            .unwrap_or_else(|| lang.pick("auto-saved", "自动保存").to_string());
        let cat = match selected {
            0 | 9 | 10 | 11 | 12 => lang.pick("EXPERIENCE", "体验"),
            4 | 5 | 14 | 15 => lang.pick("DOWNLOAD", "下载引擎"),
            _ => lang.pick("LAUNCH", "启动参数"),
        };
        let lines = vec![
            Line::from(vec![
                badge(cat, p.blue, p.surface),
                Span::styled(" ", Style::default().bg(p.surface)),
                Span::styled(
                    descriptions[selected],
                    Style::default().fg(p.text_dim).bg(p.surface),
                ),
            ]),
            Line::from(vec![Span::styled(
                format!(
                    "  {}/{} · {saved} · {} · {}",
                    selected + 1,
                    labels.len(),
                    lang.pick("a auto-RAM", "a 智能内存"),
                    lang.pick("R reset", "R 恢复默认")
                ),
                Style::default().fg(p.text_faint).bg(p.surface),
            )]),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: true })
                .style(Style::default().bg(p.surface)),
            help,
        );
    }
}

fn settings_value(app: &App, index: usize) -> String {
    let lang = app.lang();
    match index {
        0 => lang.label().into(),
        1 => app.settings.ram_label(),
        2 => {
            if app.settings.width == 0 {
                lang.pick("Auto", "自动").into()
            } else {
                format!("{} px", app.settings.width)
            }
        }
        3 => {
            if app.settings.height == 0 {
                lang.pick("Auto", "自动").into()
            } else {
                format!("{} px", app.settings.height)
            }
        }
        4 => format!("{}", app.settings.threads),
        5 => match app.settings.source.as_str() {
            "official" => lang.pick("Official only", "仅官方").into(),
            "bmcl" => "BMCLAPI".into(),
            _ => lang.pick("Auto", "自动").into(),
        },
        6 => {
            if app.settings.java.trim().is_empty() {
                lang.pick("auto-detect", "自动检测").into()
            } else {
                theme::truncate_chars(
                    Path::new(&app.settings.java)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(&app.settings.java),
                    24,
                )
            }
        }
        7 => {
            if app.settings.jvm_args.trim().is_empty() {
                lang.pick("none", "无").into()
            } else {
                theme::truncate_chars(&app.settings.jvm_args, 28)
            }
        }
        8 => app.settings.gc.to_uppercase(),
        9 => if app.settings.reduced_motion {
            lang.pick("On", "开")
        } else {
            lang.pick("Off", "关")
        }
        .into(),
        10 => if app.settings.splash {
            lang.pick("On", "开")
        } else {
            lang.pick("Off", "关")
        }
        .into(),
        11 => app.ux_mode().label(lang).into(),
        12 => app.theme_id().label(lang).into(),
        13 => if app.settings.fullscreen {
            lang.pick("On", "开")
        } else {
            lang.pick("Off", "关")
        }
        .into(),
        14 => app.settings.max_speed_label(lang),
        15 => if app.settings.chunked_download {
            lang.pick("On", "开")
        } else {
            lang.pick("Off", "关")
        }
        .into(),
        _ => String::new(),
    }
}

fn settings_preview(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let block = panel(
        lang.pick("PROFILE PREVIEW", "配置预览"),
        p.blue,
        false,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let version = app
        .settings
        .active_version
        .clone()
        .unwrap_or_else(|| lang.pick("<version>", "<版本>").into());
    let loader = app
        .active_loader()
        .unwrap_or_else(|| "vanilla".into())
        .to_lowercase();
    let (width, height) = app.settings.window();
    let window = if app.settings.fullscreen {
        lang.pick("Fullscreen", "全屏").into()
    } else {
        match (width, height) {
            (Some(width), Some(height)) => format!("{width}×{height}"),
            _ => lang.pick("game default", "游戏默认").into(),
        }
    };
    let java = if app.settings.java.trim().is_empty() {
        app.java_path
            .as_deref()
            .map(|path| {
                Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(path)
                    .to_string()
            })
            .unwrap_or_else(|| lang.pick("auto-detect", "自动检测").into())
    } else {
        app.settings.java.clone()
    };
    let source = match app.settings.source.as_str() {
        "official" => lang.pick("official", "官方"),
        "bmcl" => "BMCLAPI",
        _ => lang.pick("auto", "自动"),
    };
    let mut command = format!(
        "hot-rs-launcher play -v {} --ram {}",
        version,
        app.settings.ram_label().replace(' ', "")
    );
    if loader != "vanilla" {
        command.push_str(&format!(" --{loader}"));
    }
    if app.settings.gc != "auto" {
        command.push_str(&format!(" --gc {}", app.settings.gc));
    }
    if app.settings.fullscreen {
        command.push_str(" --fullscreen");
    }
    if app.settings.max_speed_bps > 0 {
        command.push_str(&format!(" --max-speed {}", app.settings.max_speed_bps));
    }
    if !app.settings.chunked_download {
        command.push_str(" --no-chunked");
    }
    if !app.settings.jvm_args.trim().is_empty() {
        command.push_str(&format!(" --jvm-args '{}'", app.settings.jvm_args));
    }

    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                lang.pick("Launch profile", "启动配置"),
                Style::default()
                    .fg(p.text)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ", Style::default().bg(p.surface)),
            badge(app.theme_id().label(lang), p.cyan, p.surface),
        ]),
        Line::from(""),
        kv(
            lang.pick("Memory", "内存"),
            app.settings.ram_label(),
            p.gold,
        ),
    ];

    if let Some(host_mb) = app.host_memory_mb {
        let ratio = (app.settings.ram_mb as f64 / host_mb.max(1) as f64).clamp(0.0, 1.0);
        let bar_color = if ratio > 0.75 { p.red } else { p.green };
        let rec = crate::util::recommended_ram_for_host(Some(host_mb));
        let mut bar_spans = vec![Span::styled("  ", Style::default().bg(p.surface))];
        bar_spans.extend(meter_spans(ratio, 14, bar_color, p.surface));
        bar_spans.push(Span::styled(
            format!(
                " {:.0}% ({:.0}G · rec {}M)",
                ratio * 100.0,
                host_mb as f64 / 1024.0,
                rec
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        ));
        lines.push(Line::from(bar_spans));
    }

    lines.extend([
        kv(lang.pick("Window", "窗口"), window, p.cyan),
        kv(
            lang.pick("Download", "下载"),
            format!(
                "{}t · {source} · {}",
                app.settings.threads,
                app.settings.max_speed_label(lang)
            ),
            p.blue,
        ),
        kv(
            "Java",
            theme::truncate_chars(&java, inner.width.saturating_sub(14) as usize),
            p.green,
        ),
        kv(
            lang.pick("GC", "GC"),
            app.settings.gc.to_uppercase(),
            p.purple,
        ),
        kv(
            lang.pick("UX Mode", "体验模式"),
            app.ux_mode().label(lang).into(),
            p.gold,
        ),
        Line::from(""),
        Line::from(vec![Span::styled(
            lang.pick("Equivalent CLI", "等效命令"),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]),
        Line::from(vec![Span::styled(
            command,
            Style::default().fg(p.lime).bg(p.surface),
        )]),
        Line::from(""),
        Line::from(vec![Span::styled(
            lang.pick(
                "CLI-ONLY principle: every TUI setting maps 1:1 to CLI flags.",
                "CLI-ONLY 原则：TUI 的每一项配置均与 CLI 参数完全对应。",
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]),
    ]);

    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
        inner,
    );
}

// ── logs ──────────────────────────────────────────────────────────

fn logs(frame: &mut Frame, app: &App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let visible_indices = app.filtered_log_indices();
    let level_tag = match app.log_min_level {
        1 => lang.pick("WARN+", "警告+"),
        2 => lang.pick("ERROR", "仅错误"),
        _ => lang.pick("ALL", "全部"),
    };
    let count_str = if visible_indices.len() == app.logs.len() {
        format!("{}", app.logs.len())
    } else {
        format!("{}/{}", visible_indices.len(), app.logs.len())
    };
    let block = panel(
        format!(
            "{} · {count_str}  ·  {level_tag}  ·  {}",
            lang.pick("ACTIVITY", "活动"),
            if app.log_follow {
                lang.pick("LIVE", "实时")
            } else {
                lang.pick("PAUSED", "暂停")
            }
        ),
        p.pink,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }
    if app.logs.is_empty() {
        empty_state(
            frame,
            area,
            "≡",
            lang.pick("The log is empty", "日志为空"),
            &[lang.pick(
                "Launches, downloads and UI actions appear here.",
                "启动、下载和界面操作会显示在这里。",
            )],
            p.pink,
            t,
        );
        return;
    }
    let filter_active = app.log_filtering || !app.log_filter.value().is_empty();
    let list_area = if filter_active && inner.height >= 2 {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);
        let filter_line = Line::from(
            std::iter::once(Span::styled(
                " ⌕ ",
                Style::default()
                    .fg(if app.log_filtering {
                        p.pink
                    } else {
                        p.text_faint
                    })
                    .bg(p.surface_alt)
                    .add_modifier(Modifier::BOLD),
            ))
            .chain(
                input_line(
                    &app.log_filter,
                    rows[0].width.saturating_sub(4),
                    app.log_filtering,
                    t,
                    p.surface_alt,
                    lang.pick(
                        "filter activity log… (enter done · esc clear)",
                        "筛选活动日志…（回车确认 · esc 清除）",
                    ),
                )
                .spans,
            )
            .collect::<Vec<_>>(),
        );
        frame.render_widget(
            Paragraph::new(filter_line).style(Style::default().bg(p.surface_alt)),
            rows[0],
        );
        rows[1]
    } else {
        inner
    };
    if visible_indices.is_empty() {
        empty_state(
            frame,
            list_area,
            "⌕",
            lang.pick("No matching log entries", "没有匹配的日志条目"),
            &[lang.pick(
                "Press esc to clear filters or e to change severity level.",
                "按 esc 清除筛选条件，或按 e 切换日志级别。",
            )],
            p.pink,
            t,
        );
        return;
    }
    let visible = list_area.height as usize;
    let end = visible_indices.len().saturating_sub(app.log_offset);
    let start = end.saturating_sub(visible);
    let lines: Vec<Line> = visible_indices[start..end]
        .iter()
        .map(|&idx| log_line(&app.logs[idx], list_area.width))
        .collect();
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(p.surface)),
        list_area,
    );
    if !app.log_follow && list_area.width > 3 {
        let indicator = Rect {
            x: list_area.x + list_area.width.saturating_sub(2),
            y: list_area.y,
            width: 2,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                "↕",
                Style::default().fg(p.pink).bg(p.surface),
            )]))
            .alignment(Alignment::Right),
            indicator,
        );
    }
}

// ── search overlay & resource detail page ─────────────────────────

fn discover_accent(kind: DiscoverKind, p: &theme::Palette) -> Color {
    match kind {
        DiscoverKind::Mods => p.purple,
        DiscoverKind::ResourcePacks => p.orange,
        DiscoverKind::Shaders => p.cyan,
        DiscoverKind::DataPacks => p.lime,
        DiscoverKind::Modpacks => p.gold,
    }
}

pub fn render_search(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    if app.search.detail.open {
        render_search_detail(frame, app, area, t);
        return;
    }
    let p = theme::palette();
    let lang = app.lang();
    let zh = lang == Lang::Chinese;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Min(4),
        ])
        .split(area);

    // Row 0: HMCL/PCL2-style resource type tabs (Mods / Resource packs / Shaders / Data packs / Modpacks).
    let tab_area = rows[0];
    frame.render_widget(
        Block::default().style(Style::default().bg(p.surface)),
        tab_area,
    );
    let mut tab_spans: Vec<Span<'static>> = vec![Span::styled(" ", Style::default().bg(p.surface))];
    let mut cursor_x = tab_area.x.saturating_add(1);
    for (idx, kind) in DiscoverKind::ALL.iter().enumerate() {
        let active = *kind == app.search.kind;
        let kind_color = discover_accent(*kind, p);
        let label = format!(" {} ", kind.title(zh));
        let label_w = theme::display_width(&label) as u16;
        if cursor_x.saturating_add(label_w) > tab_area.x.saturating_add(tab_area.width) {
            break;
        }
        if active {
            tab_spans.push(Span::styled(
                label,
                Style::default()
                    .fg(p.bg)
                    .bg(kind_color)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            tab_spans.push(Span::styled(
                label,
                Style::default().fg(p.text_dim).bg(p.surface_alt),
            ));
        }
        register_mouse(
            Rect {
                x: cursor_x,
                y: tab_area.y,
                width: label_w,
                height: 1,
            },
            MouseAction::SearchKindTab(idx),
        );
        cursor_x = cursor_x.saturating_add(label_w).saturating_add(1);
        tab_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
    }
    let target_pill = match (
        app.settings.active_version.as_deref(),
        app.active_loader_id().as_deref(),
    ) {
        (Some(mc), Some(loader)) => format!("MC {mc} · {loader}"),
        (Some(mc), None) => format!("MC {mc}"),
        _ => lang.pick("Any MC", "任意 MC").to_string(),
    };
    let pill_w = theme::display_width(&target_pill) as u16 + 3;
    if cursor_x.saturating_add(pill_w) < tab_area.x.saturating_add(tab_area.width) {
        tab_spans.push(Span::styled(
            format!(" {target_pill} "),
            Style::default().fg(p.cyan).bg(p.surface),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(tab_spans)).style(Style::default().bg(p.surface)),
        tab_area,
    );

    let input_focused = app.search.focus == SearchFocus::Input;
    let accent = discover_accent(app.search.kind, p);
    let mode = if app.search.browse {
        lang.pick("BROWSE", "浏览")
    } else {
        lang.pick("SEARCH", "搜索")
    };
    let input_block = panel(
        format!("{mode} · {}", app.search.kind.title(zh)),
        accent,
        input_focused,
        t,
        p.surface,
    );
    let input_inner = input_block.inner(rows[1]);
    frame.render_widget(input_block, rows[1]);
    register_mouse(rows[1], MouseAction::SearchInput);
    if input_inner.height > 0 {
        let mut spans = vec![Span::styled(
            " ⌕  ",
            Style::default()
                .fg(p.cyan)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        )];
        spans.extend(
            input_line(
                &app.search.input,
                input_inner.width.saturating_sub(4),
                input_focused,
                t,
                p.surface,
                lang.pick(
                    "browse popular · type to search · enter",
                    "浏览热门 · 输入搜索 · 回车",
                ),
            )
            .spans,
        );
        if app.search.loading {
            spans.push(Span::styled(
                format!(
                    "  {} {}…",
                    theme::spinner(app.frame),
                    lang.pick("searching", "搜索中")
                ),
                Style::default().fg(p.gold).bg(p.surface),
            ));
        } else if !app.search.results.is_empty() {
            spans.push(Span::styled(
                format!(
                    "  {} {}",
                    app.search.results.len(),
                    lang.pick("results", "个结果")
                ),
                Style::default().fg(p.text_faint).bg(p.surface),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(p.surface)),
            input_inner,
        );
    }

    let page_label = if zh {
        format!("第 {} 页", app.search.page + 1)
    } else {
        format!("page {}", app.search.page + 1)
    };
    let sort_label = if zh {
        format!("排序 {}", app.search.sort)
    } else {
        format!("sort {}", app.search.sort)
    };
    let category_label = if zh {
        format!("分类 {}", app.search.category.as_deref().unwrap_or("all"))
    } else {
        format!(
            "category {}",
            app.search.category.as_deref().unwrap_or("all")
        )
    };
    let total_label = if zh {
        format!("共 {} 个", app.search.total_hits)
    } else {
        format!("{} total", app.search.total_hits)
    };
    let hints = lang.pick(
        "enter detail · I install · t type · [ ] page · b browse · c cat",
        "回车详情 · I 快捷安装 · t 切类型 · [ ] 翻页 · b 热门 · c 分类",
    );
    let info =
        format!(" ◆ {page_label} · {sort_label} · {category_label} · {total_label} · {hints}");
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            theme::truncate_width(&info, area.width as usize),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]))
        .style(Style::default().bg(p.surface)),
        rows[2],
    );

    let results = panel(
        format!(
            "{} · {}",
            lang.pick("RESULTS", "结果"),
            app.search.kind.title(zh)
        ),
        accent,
        !input_focused,
        t,
        p.surface,
    );
    let results_inner = results.inner(rows[3]);
    frame.render_widget(results, rows[3]);
    if results_inner.height == 0 {
        return;
    }
    if let Some(error) = app.search.error.as_ref() {
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(vec![Span::styled(
                    lang.pick("✕  Search failed", "✕  搜索失败"),
                    Style::default()
                        .fg(p.red)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                )]),
                Line::from(""),
                Line::from(vec![Span::styled(
                    theme::truncate_width(error, results_inner.width as usize),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]),
                Line::from(""),
                Line::from(vec![Span::styled(
                    lang.pick(
                        "Press enter to retry, or esc to close.",
                        "按回车重试，或按 Esc 关闭。",
                    ),
                    Style::default().fg(p.text_faint).bg(p.surface),
                )]),
            ])
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
            results_inner,
        );
        return;
    }
    if app.search.loading && app.search.results.is_empty() {
        let mut lines = Vec::new();
        for index in 0..(results_inner.height as usize / 2).min(5) {
            let shimmer = theme::pulse(t * 1.4 + index as f64 * 0.5, 2.5);
            let width = results_inner.width as usize;
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {} ", theme::spinner(app.frame + index as u64 * 3)),
                    Style::default().fg(p.cyan).bg(p.surface),
                ),
                Span::styled(
                    "░".repeat(width.saturating_sub(6)),
                    Style::default()
                        .fg(theme::mix(p.surface, p.cyan, 0.14 + shimmer * 0.25))
                        .bg(p.surface),
                ),
            ]));
            lines.push(Line::from(""));
        }
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(p.surface)),
            results_inner,
        );
        return;
    }
    if app.search.results.is_empty() {
        empty_state(
            frame,
            rows[3],
            "⌕",
            lang.pick("Nothing to show", "没有内容"),
            &[
                lang.pick(
                    "Press b to browse popular projects, or type a query.",
                    "按 b 浏览热门项目，或输入关键词搜索。",
                ),
                lang.pick(
                    "Press t to switch between mods, packs, shaders, data packs & modpacks.",
                    "按 t 在模组、资源包、光影、数据包、整合包之间切换。",
                ),
            ],
            accent,
            t,
        );
        return;
    }
    let items: Vec<ListItem> = app
        .search
        .results
        .iter()
        .enumerate()
        .map(|(index, hit)| {
            let selection = index == app.search.selected;
            let bg = if selection {
                theme::mix(p.surface, accent, 0.14)
            } else {
                p.surface
            };
            let installed = if hit.installed {
                match hit.installed_version.as_deref() {
                    Some(version) if !version.is_empty() => {
                        format!("  [{} {version}]", lang.pick("installed", "已安装"))
                    }
                    _ => format!("  [{}]", lang.pick("installed", "已安装")),
                }
            } else {
                String::new()
            };
            let detail_hint = if selection {
                if zh {
                    "  › 回车进入详情"
                } else {
                    "  › enter detail"
                }
            } else {
                ""
            };
            let title_max = (results_inner.width as usize).saturating_sub(24).max(16);
            let title = format!(
                "{}{}{}",
                theme::truncate_width(&hit.title, title_max),
                installed,
                detail_hint,
            );
            let author = if hit.author == "unknown" {
                lang.pick("unknown", "未知")
            } else {
                &hit.author
            };
            let support = if app.search.kind == DiscoverKind::Shaders {
                let support = ShaderSupport::from_labels(hit.loaders.iter().map(String::as_str));
                if support.is_empty() {
                    String::new()
                } else if zh {
                    format!(" · 光影加载器 {}", support.summary(true))
                } else {
                    format!(" · shader loaders {}", support.label())
                }
            } else {
                String::new()
            };
            let meta = if zh {
                format!(
                    "作者 {} · {} 次下载{}{}",
                    author,
                    format_num(hit.downloads),
                    support,
                    if hit.categories.is_empty() {
                        " · 未分类".to_string()
                    } else {
                        format!(" · {}", hit.categories)
                    }
                )
            } else {
                format!(
                    "by {} · {} downloads{}{}",
                    author,
                    format_num(hit.downloads),
                    support,
                    if hit.categories.is_empty() {
                        " · uncategorized".into()
                    } else {
                        format!(" · {}", hit.categories)
                    }
                )
            };
            let description = theme::truncate_width(
                if hit.description.is_empty() {
                    lang.pick("No description", "无描述")
                } else {
                    &hit.description
                },
                results_inner.width.saturating_sub(5) as usize,
            );
            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(
                        " ◆ ",
                        Style::default()
                            .fg(if selection { accent } else { p.text_faint })
                            .bg(bg),
                    ),
                    Span::styled(
                        title,
                        Style::default()
                            .fg(p.text)
                            .bg(bg)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("   ", Style::default().bg(bg)),
                    Span::styled(description, Style::default().fg(p.text_dim).bg(bg)),
                ]),
                Line::from(vec![
                    Span::styled("   ", Style::default().bg(bg)),
                    Span::styled(
                        theme::truncate_width(
                            &meta,
                            results_inner.width.saturating_sub(5) as usize,
                        ),
                        Style::default().fg(p.text_faint).bg(bg),
                    ),
                ]),
                Line::from(""),
            ])
        })
        .collect();
    let list = List::new(items)
        .highlight_symbol("▌")
        .highlight_style(Style::default().bg(theme::mix(p.surface, accent, 0.14)))
        .style(Style::default().bg(p.surface));
    let item_height = 4usize;
    let visible_items = (results_inner.height as usize / item_height).max(1);
    let offset = window_offset(app.search.selected, app.search.results.len(), visible_items);
    let mut state = ListState::default()
        .with_offset(offset)
        .with_selected(Some(app.search.selected));
    frame.render_stateful_widget(list, results_inner, &mut state);
    let count = visible_items.min(app.search.results.len().saturating_sub(offset));
    for slot in 0..count {
        let y = results_inner.y + (slot * item_height) as u16;
        let height = item_height
            .min((results_inner.y + results_inner.height).saturating_sub(y) as usize)
            as u16;
        register_mouse(
            Rect {
                x: results_inner.x,
                y,
                width: results_inner.width,
                height,
            },
            MouseAction::SearchRow(offset + slot),
        );
    }
}

fn render_search_detail(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let p = theme::palette();
    let lang = app.lang();
    let zh = lang == Lang::Chinese;
    let detail_kind = app
        .search
        .detail
        .detail
        .as_ref()
        .and_then(|d| d.kind())
        .unwrap_or(app.search.kind);
    let accent = discover_accent(detail_kind, p);
    let banner_h = if area.height >= 20 { 5 } else { 4 };
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(banner_h),
            Constraint::Length(1),
            Constraint::Min(6),
        ])
        .split(area);

    // ── 1. Project Header Banner ───────────────────────────────────
    let banner_title = if zh {
        format!("资源详情 · {}", detail_kind.title(true))
    } else {
        format!("DETAIL · {}", detail_kind.title(false).to_uppercase())
    };
    let banner_block = panel(banner_title, accent, true, t, p.surface);
    let banner_inner = banner_block.inner(rows[0]);
    frame.render_widget(banner_block, rows[0]);

    if banner_inner.height > 0 {
        let back_label = if app.search.detail.history.is_empty() {
            lang.pick(" ← Back ", " ← 返回 ")
        } else if zh {
            " ← 上一级 "
        } else {
            " ← Parent "
        };
        let back_w = theme::display_width(back_label) as u16;
        register_mouse(
            Rect {
                x: banner_inner.x,
                y: banner_inner.y,
                width: back_w.min(banner_inner.width),
                height: 1,
            },
            MouseAction::DetailBack,
        );
        let project_title = app
            .search
            .detail
            .detail
            .as_ref()
            .map(|d| d.title.as_str())
            .unwrap_or(app.search.detail.title.as_str());
        let mut row0_spans: Vec<Span<'static>> = vec![
            Span::styled(
                back_label.to_string(),
                Style::default()
                    .fg(p.bg)
                    .bg(p.cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" ", Style::default().bg(p.surface)),
        ];
        let mut cur_x = banner_inner.x.saturating_add(back_w).saturating_add(1);
        let title_budget = (banner_inner.width as usize)
            .saturating_sub(back_w as usize + 26)
            .max(12);
        let shown_title = theme::truncate_width(project_title, title_budget);
        cur_x = cur_x.saturating_add(theme::display_width(&shown_title) as u16);
        row0_spans.push(Span::styled(
            shown_title,
            Style::default()
                .fg(p.text)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ));
        if let Some(detail) = app.search.detail.detail.as_ref() {
            if let Some(rec) = detail.recommended_version() {
                let rec_label = if zh {
                    format!(
                        " ★ 推荐 {} ",
                        theme::truncate_width(&rec.version_number, 18)
                    )
                } else {
                    format!(" ★ Rec {} ", theme::truncate_width(&rec.version_number, 18))
                };
                let rec_w = theme::display_width(&rec_label) as u16;
                if cur_x.saturating_add(rec_w + 2)
                    <= banner_inner.x.saturating_add(banner_inner.width)
                {
                    row0_spans.push(Span::styled("  ", Style::default().bg(p.surface)));
                    cur_x = cur_x.saturating_add(2);
                    row0_spans.push(Span::styled(
                        rec_label,
                        Style::default()
                            .fg(p.bg)
                            .bg(p.gold)
                            .add_modifier(Modifier::BOLD),
                    ));
                    register_mouse(
                        Rect {
                            x: cur_x,
                            y: banner_inner.y,
                            width: rec_w,
                            height: 1,
                        },
                        MouseAction::DetailInstallRecommended,
                    );
                    cur_x = cur_x.saturating_add(rec_w);
                }
            }
            if let Some(inst) = detail.installed_version.as_deref() {
                let inst_label = if zh {
                    format!(" ✓ 已安装 {inst} ")
                } else {
                    format!(" ✓ Installed {inst} ")
                };
                let inst_w = theme::display_width(&inst_label) as u16;
                if cur_x.saturating_add(inst_w + 1)
                    <= banner_inner.x.saturating_add(banner_inner.width)
                {
                    row0_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
                    row0_spans.push(soft_badge(inst_label.trim(), p.green, p.surface));
                }
            }
        }
        let mut banner_lines = vec![Line::from(row0_spans)];
        if banner_inner.height >= 2 {
            if let Some(detail) = app.search.detail.detail.as_ref() {
                let loaders_str = if detail.supported_loaders.is_empty() {
                    "-".to_string()
                } else {
                    detail.supported_loaders.join("/")
                };
                let stats = if zh {
                    format!(
                        "↓ {} 次下载 · ♥ {} 收藏 · {} · 加载器 {} · 共 {} 个版本",
                        format_num(detail.downloads),
                        format_num(detail.followers),
                        detail.license,
                        loaders_str,
                        detail.versions.len()
                    )
                } else {
                    format!(
                        "↓ {} downloads · ♥ {} followers · {} · loaders {} · {} versions",
                        format_num(detail.downloads),
                        format_num(detail.followers),
                        detail.license,
                        loaders_str,
                        detail.versions.len()
                    )
                };
                banner_lines.push(Line::from(vec![Span::styled(
                    theme::truncate_width(&stats, banner_inner.width as usize),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]));
            } else if app.search.detail.loading {
                banner_lines.push(Line::from(vec![Span::styled(
                    format!(
                        "{} {}",
                        theme::spinner(app.frame),
                        lang.pick(
                            "Fetching project metadata, versions & dependencies from Modrinth…",
                            "正在从 Modrinth 加载项目信息、版本列表与依赖关系…",
                        )
                    ),
                    Style::default().fg(p.gold).bg(p.surface),
                )]));
            } else if let Some(err) = app.search.detail.error.as_deref() {
                banner_lines.push(Line::from(vec![Span::styled(
                    theme::truncate_width(err, banner_inner.width as usize),
                    Style::default().fg(p.red).bg(p.surface),
                )]));
            }
        }
        if banner_inner.height >= 3 {
            if let Some(detail) = app.search.detail.detail.as_ref() {
                let desc = if detail.description.is_empty() {
                    lang.pick("No description", "无简介")
                } else {
                    detail.description.as_str()
                };
                banner_lines.push(Line::from(vec![Span::styled(
                    theme::truncate_width(desc, banner_inner.width as usize),
                    Style::default().fg(p.text_faint).bg(p.surface),
                )]));
            }
        }
        frame.render_widget(
            Paragraph::new(banner_lines).style(Style::default().bg(p.surface)),
            banner_inner,
        );
    }

    // ── 2. Interactive Filter Strip ────────────────────────────────
    let filter_area = rows[1];
    frame.render_widget(
        Block::default().style(Style::default().bg(p.surface)),
        filter_area,
    );
    let mc_text = app
        .search
        .detail
        .mc_filter
        .as_deref()
        .unwrap_or_else(|| lang.pick("All", "全部"));
    let loader_text = app
        .search
        .detail
        .loader_filter
        .as_deref()
        .unwrap_or_else(|| lang.pick("All", "全部"));
    let compat_label = if app.search.detail.compatible_only {
        lang.pick("[a] Compat only", "[a] 仅适配当前")
    } else {
        lang.pick("[a] All builds", "[a] 显示全部版本")
    };
    let pills: Vec<(String, Color, bool, MouseAction)> = vec![
        (
            format!(" [m] MC:{mc_text} "),
            p.cyan,
            app.search.detail.mc_filter.is_some(),
            MouseAction::DetailFilterMc,
        ),
        (
            format!(" [l] {}:{loader_text} ", lang.pick("Loader", "加载器")),
            p.purple,
            app.search.detail.loader_filter.is_some(),
            MouseAction::DetailFilterLoader,
        ),
        (
            format!(" [c] {} ", app.search.detail.channel.label(zh)),
            p.blue,
            app.search.detail.channel != crate::discover::ChannelFilter::All,
            MouseAction::DetailFilterChannel,
        ),
        (
            format!(" [s] {} ", app.search.detail.sort.label(zh)),
            p.gold,
            true,
            MouseAction::DetailFilterSort,
        ),
        (
            format!(" {compat_label} "),
            p.green,
            app.search.detail.compatible_only,
            MouseAction::DetailFilterCompat,
        ),
    ];
    let mut filter_spans: Vec<Span<'static>> =
        vec![Span::styled(" ", Style::default().bg(p.surface))];
    let mut fx = filter_area.x.saturating_add(1);
    for (text, color, active, action) in pills {
        let w = theme::display_width(&text) as u16;
        if fx.saturating_add(w) > filter_area.x.saturating_add(filter_area.width) {
            break;
        }
        let style = if active {
            Style::default()
                .fg(color)
                .bg(theme::mix(p.surface, color, 0.20))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(p.text_dim).bg(p.surface_alt)
        };
        filter_spans.push(Span::styled(text, style));
        register_mouse(
            Rect {
                x: fx,
                y: filter_area.y,
                width: w,
                height: 1,
            },
            action,
        );
        fx = fx.saturating_add(w).saturating_add(1);
        filter_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
    }
    frame.render_widget(
        Paragraph::new(Line::from(filter_spans)).style(Style::default().bg(p.surface)),
        filter_area,
    );

    // ── 3. Master-Detail Body ──────────────────────────────────────
    let body = rows[2];
    if app.search.detail.loading && app.search.detail.detail.is_none() {
        let loading_block = panel(
            lang.pick("VERSIONS", "版本列表"),
            accent,
            false,
            t,
            p.surface,
        );
        let inner = loading_block.inner(body);
        frame.render_widget(loading_block, body);
        let mut lines = Vec::new();
        for idx in 0..(inner.height as usize / 2).min(6) {
            let shimmer = theme::pulse(t * 1.4 + idx as f64 * 0.5, 2.5);
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {} ", theme::spinner(app.frame + idx as u64 * 3)),
                    Style::default().fg(accent).bg(p.surface),
                ),
                Span::styled(
                    "░".repeat((inner.width as usize).saturating_sub(6)),
                    Style::default()
                        .fg(theme::mix(p.surface, accent, 0.14 + shimmer * 0.25))
                        .bg(p.surface),
                ),
            ]));
            lines.push(Line::from(""));
        }
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(p.surface)),
            inner,
        );
        return;
    }

    if let Some(err) = app.search.detail.error.as_deref() {
        if app.search.detail.detail.is_none() {
            let err_block = panel(
                lang.pick("DETAIL ERROR", "加载失败"),
                p.red,
                true,
                t,
                p.surface,
            );
            let inner = err_block.inner(body);
            frame.render_widget(err_block, body);
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(vec![Span::styled(
                        lang.pick("✕  Could not load project detail", "✕  无法加载项目详情"),
                        Style::default()
                            .fg(p.red)
                            .bg(p.surface)
                            .add_modifier(Modifier::BOLD),
                    )]),
                    Line::from(""),
                    Line::from(vec![Span::styled(
                        err.to_string(),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    )]),
                    Line::from(""),
                    Line::from(vec![Span::styled(
                        lang.pick(
                            "Press r to retry, or Esc to go back to search results.",
                            "按 r 重试，或按 Esc 返回搜索结果。",
                        ),
                        Style::default().fg(p.text_faint).bg(p.surface),
                    )]),
                ])
                .wrap(Wrap { trim: true })
                .style(Style::default().bg(p.surface)),
                inner,
            );
            return;
        }
    }

    let Some(detail) = app.search.detail.detail.as_ref() else {
        return;
    };
    let filtered = app.search.detail.filtered_indices();
    let (left_area, right_area) = split_master_detail(body, 46);

    // ── Left Pane: Version List ────────────────────────────────────
    let list_title = if filtered.is_empty() {
        format!(
            "{} · 0/{}",
            lang.pick("VERSIONS", "版本列表"),
            detail.versions.len()
        )
    } else {
        format!(
            "{} · {}/{} ({})",
            lang.pick("VERSIONS", "版本列表"),
            app.search.detail.selected + 1,
            filtered.len(),
            detail.versions.len()
        )
    };
    let left_block = panel(list_title, accent, true, t, p.surface);
    let left_inner = left_block.inner(left_area);
    frame.render_widget(left_block, left_area);

    if left_inner.height > 0 {
        if filtered.is_empty() {
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(vec![Span::styled(
                        lang.pick(
                            "No versions match current filters.",
                            "当前筛选条件下没有匹配的版本。",
                        ),
                        Style::default()
                            .fg(p.gold)
                            .bg(p.surface)
                            .add_modifier(Modifier::BOLD),
                    )]),
                    Line::from(""),
                    Line::from(vec![Span::styled(
                        lang.pick(
                            "Press a to show all versions, or m / l / c to adjust filters.",
                            "按 a 显示全部版本，或按 m / l / c 调整筛选条件。",
                        ),
                        Style::default().fg(p.text_dim).bg(p.surface),
                    )]),
                ])
                .wrap(Wrap { trim: true })
                .style(Style::default().bg(p.surface)),
                left_inner,
            );
        } else {
            let item_height = if left_inner.height >= 8 {
                2usize
            } else {
                1usize
            };
            let visible_items = (left_inner.height as usize / item_height).max(1);
            let offset = window_offset(app.search.detail.selected, filtered.len(), visible_items);
            let row_w = left_inner.width.saturating_sub(2) as usize;

            let items: Vec<ListItem> = filtered
                .iter()
                .enumerate()
                .map(|(slot, &vidx)| {
                    let ver = &detail.versions[vidx];
                    let is_sel = slot == app.search.detail.selected;
                    let bg = if is_sel {
                        theme::mix(p.surface, accent, 0.16)
                    } else {
                        p.surface
                    };
                    let (ch_tag, ch_color) = match ver.version_type.as_str() {
                        "release" => ("[R]", p.green),
                        "beta" => ("[B]", p.gold),
                        _ => ("[A]", p.red),
                    };
                    let (match_dot, match_color) = if ver.recommended {
                        ("★", p.gold)
                    } else if ver.mc_match == MatchLevel::Mismatch
                        || ver.loader_match == MatchLevel::Mismatch
                    {
                        ("✕", p.red)
                    } else if ver.mc_match == MatchLevel::Exact
                        && ver.loader_match != MatchLevel::Compatible
                    {
                        ("●", p.green)
                    } else {
                        ("◐", p.cyan)
                    };
                    let ver_label = theme::truncate_width(
                        &ver.version_number,
                        row_w.saturating_sub(14).max(10),
                    );
                    let line1 = Line::from(vec![
                        Span::styled(
                            format!(" {match_dot} "),
                            Style::default()
                                .fg(match_color)
                                .bg(bg)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("{ch_tag} "),
                            Style::default()
                                .fg(ch_color)
                                .bg(bg)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            ver_label,
                            Style::default()
                                .fg(if is_sel { p.text } else { p.text_dim })
                                .bg(bg)
                                .add_modifier(if is_sel || ver.recommended {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                        Span::styled(
                            format!("  {}", short_bytes(ver.file_size)),
                            Style::default().fg(p.text_faint).bg(bg),
                        ),
                    ]);
                    if item_height == 1 {
                        ListItem::new(vec![line1])
                    } else {
                        let loaders = if ver.loaders.is_empty() {
                            "-".to_string()
                        } else {
                            ver.loaders
                                .iter()
                                .take(2)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join("/")
                        };
                        let mc_short = if ver.game_versions.is_empty() {
                            "-".to_string()
                        } else if ver.game_versions.len() > 2 {
                            format!(
                                "{},{} +{}",
                                ver.game_versions[0],
                                ver.game_versions[1],
                                ver.game_versions.len() - 2
                            )
                        } else {
                            ver.game_versions.join(",")
                        };
                        let mc_color = match ver.mc_match {
                            MatchLevel::Exact => p.green,
                            MatchLevel::Compatible => p.gold,
                            MatchLevel::Mismatch => p.red,
                            MatchLevel::Any => p.text_dim,
                        };
                        let line2_meta = format!("   {loaders} · ");
                        let date_part = if ver.date_published.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", ver.date_published)
                        };
                        let mc_budget = row_w
                            .saturating_sub(
                                theme::display_width(&line2_meta)
                                    + theme::display_width(&date_part)
                                    + 1,
                            )
                            .max(8);
                        let line2 = Line::from(vec![
                            Span::styled(line2_meta, Style::default().fg(p.purple).bg(bg)),
                            Span::styled(
                                theme::truncate_width(&mc_short, mc_budget),
                                Style::default().fg(mc_color).bg(bg),
                            ),
                            Span::styled(date_part, Style::default().fg(p.text_faint).bg(bg)),
                        ]);
                        ListItem::new(vec![line1, line2])
                    }
                })
                .collect();

            let list = List::new(items)
                .highlight_symbol("▌")
                .highlight_style(Style::default().bg(theme::mix(p.surface, accent, 0.16)))
                .style(Style::default().bg(p.surface));
            let mut state = ListState::default()
                .with_offset(offset)
                .with_selected(Some(app.search.detail.selected));
            frame.render_stateful_widget(list, left_inner, &mut state);

            let visible_count = visible_items.min(filtered.len().saturating_sub(offset));
            for slot in 0..visible_count {
                let y = left_inner.y + (slot * item_height) as u16;
                let h = item_height
                    .min((left_inner.y + left_inner.height).saturating_sub(y) as usize)
                    as u16;
                register_mouse(
                    Rect {
                        x: left_inner.x,
                        y,
                        width: left_inner.width,
                        height: h,
                    },
                    MouseAction::DetailVersionRow(offset + slot),
                );
            }
        }
    }

    // ── Right Pane: Selected Version Inspector ─────────────────────
    let right_block = panel(
        lang.pick("VERSION INSPECTOR", "版本详情与依赖"),
        p.cyan,
        false,
        t,
        p.surface,
    );
    let right_inner = right_block.inner(right_area);
    frame.render_widget(right_block, right_area);

    if right_inner.height == 0 {
        return;
    }
    let Some(ver) = app.search.detail.selected_version() else {
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                lang.pick(
                    "Select a version on the left to inspect compatibility & dependencies.",
                    "在左侧选择一个版本以查看适配信息与依赖列表。",
                ),
                Style::default().fg(p.text_faint).bg(p.surface),
            )]))
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
            right_inner,
        );
        return;
    };

    // Place the clickable action bar at the top of the inspector pane so it is
    // immediately visible and never obscured by bottom-right toast popups.
    let (action_area, info_area) = if right_inner.height >= 5 {
        let split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(3)])
            .split(right_inner);
        (Some(split[0]), split[1])
    } else {
        (None, right_inner)
    };

    let w = info_area.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut dep_mouse_rows: Vec<(u16, usize)> = Vec::new();

    // 1. Version title + channel + size + date
    let ch_color = match ver.version_type.as_str() {
        "release" => p.green,
        "beta" => p.gold,
        _ => p.red,
    };
    lines.push(Line::from(vec![
        Span::styled(
            theme::truncate_width(&ver.version_number, w.saturating_sub(24).max(12)),
            Style::default()
                .fg(p.text)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ", Style::default().bg(p.surface)),
        soft_badge(ver.version_type.to_uppercase(), ch_color, p.surface),
        Span::styled(
            format!(
                "  {} · {}",
                theme::format_bytes(ver.file_size),
                if ver.date_published.is_empty() {
                    "-"
                } else {
                    &ver.date_published
                }
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        ),
    ]));

    // 2. Smart Recommendation / Compatibility Verdict
    let reasons_text = ver.reasons(zh).join(" · ");
    let (verdict_tag, verdict_color) = if ver.recommended {
        (lang.pick("★ SMART RECOMMEND", "★ 智能推荐"), p.gold)
    } else if ver.is_compatible_for_target() {
        (lang.pick("✓ COMPATIBLE", "✓ 兼容当前实例"), p.green)
    } else {
        (lang.pick("⚠ MISMATCH", "⚠ 不兼容警告"), p.red)
    };
    lines.push(Line::from(vec![
        solid_badge(verdict_tag, verdict_color),
        Span::styled(" ", Style::default().bg(p.surface)),
        Span::styled(
            theme::truncate_width(
                &reasons_text,
                w.saturating_sub(theme::display_width(verdict_tag) + 4),
            ),
            Style::default().fg(verdict_color).bg(p.surface),
        ),
    ]));

    // 3. Supported MC versions (highlighting active target_mc)
    let mut mc_spans: Vec<Span<'static>> = vec![Span::styled(
        format!("{} ", lang.pick("MC:", "适配 MC:")),
        Style::default()
            .fg(p.text_faint)
            .bg(p.surface)
            .add_modifier(Modifier::BOLD),
    )];
    let mut used_w = theme::display_width(lang.pick("MC: ", "适配 MC: "));
    for (shown_mc, gv) in ver.game_versions.iter().enumerate() {
        let token = if shown_mc == 0 {
            gv.clone()
        } else {
            format!(", {gv}")
        };
        let tw = theme::display_width(&token);
        if used_w + tw + 6 > w && shown_mc > 0 {
            let rem = ver.game_versions.len() - shown_mc;
            mc_spans.push(Span::styled(
                format!(" +{rem}"),
                Style::default().fg(p.text_faint).bg(p.surface),
            ));
            break;
        }
        let is_target = detail
            .target_mc
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case(gv));
        mc_spans.push(Span::styled(
            token,
            if is_target {
                Style::default()
                    .fg(p.green)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(p.text_dim).bg(p.surface)
            },
        ));
        used_w += tw;
    }
    if ver.game_versions.is_empty() {
        mc_spans.push(Span::styled(
            "-",
            Style::default().fg(p.text_faint).bg(p.surface),
        ));
    }
    lines.push(Line::from(mc_spans));

    // 4. Supported Loaders
    let mut loader_spans: Vec<Span<'static>> = vec![Span::styled(
        format!("{} ", lang.pick("Loaders:", "加载器:")),
        Style::default()
            .fg(p.text_faint)
            .bg(p.surface)
            .add_modifier(Modifier::BOLD),
    )];
    if ver.loaders.is_empty() {
        loader_spans.push(Span::styled(
            "-",
            Style::default().fg(p.text_faint).bg(p.surface),
        ));
    } else {
        for loader in ver.loaders.iter().take(6) {
            let is_target = detail
                .target_loader
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(loader));
            let color = if is_target {
                p.green
            } else {
                match loader.to_ascii_lowercase().as_str() {
                    "fabric" => p.purple,
                    "quilt" => p.pink,
                    "neoforge" => p.orange,
                    "forge" => p.blue,
                    "iris" => p.cyan,
                    "optifine" => p.gold,
                    _ => p.lime,
                }
            };
            loader_spans.push(soft_badge(loader, color, p.surface));
            loader_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
        }
    }
    lines.push(Line::from(loader_spans));

    // 5. Dependencies (clickable / `g` drill-down)
    let missing_req = ver.missing_required_count();
    let dep_header = if zh {
        if missing_req > 0 {
            format!(
                "依赖列表 ({} · 缺 {} 必需) · d 切换 · g 查看依赖",
                ver.dependencies.len(),
                missing_req
            )
        } else {
            format!(
                "依赖列表 ({}) · d 切换 · g 进入依赖详情",
                ver.dependencies.len()
            )
        }
    } else if missing_req > 0 {
        format!(
            "Dependencies ({} · {} missing req) · d cycle · g open",
            ver.dependencies.len(),
            missing_req
        )
    } else {
        format!(
            "Dependencies ({}) · d cycle · g open dep",
            ver.dependencies.len()
        )
    };
    lines.push(Line::from(vec![Span::styled(
        theme::truncate_width(&dep_header, w),
        Style::default()
            .fg(p.cyan)
            .bg(p.surface)
            .add_modifier(Modifier::BOLD),
    )]));

    if ver.dependencies.is_empty() {
        lines.push(Line::from(vec![Span::styled(
            lang.pick("  None", "  无外部依赖"),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]));
    } else {
        let mut inspect_idx = 0usize;
        let max_dep_rows = (info_area.height as usize)
            .saturating_sub(lines.len())
            .min(8);
        for dep in ver.dependencies.iter().take(max_dep_rows) {
            let inspectable = dep.slug.is_some() || dep.project_id.is_some();
            let is_focused = inspectable && inspect_idx == app.search.detail.dep_cursor;
            let row_bg = if is_focused {
                theme::mix(p.surface, p.cyan, 0.16)
            } else {
                p.surface
            };
            let (tag, tag_color) = match dep.dependency_type.as_str() {
                "required" => (lang.pick("REQ", "必需"), p.orange),
                "optional" => (lang.pick("OPT", "可选"), p.cyan),
                "incompatible" => (lang.pick("CONFLICT", "冲突"), p.red),
                "embedded" => (lang.pick("EMB", "内置"), p.text_faint),
                _ => (lang.pick("DEP", "依赖"), p.text_dim),
            };
            let (status_str, status_color) = if dep.dependency_type == "incompatible" {
                if dep.installed {
                    (lang.pick(" ⚠ INSTALLED", " ⚠ 已安装冲突"), p.red)
                } else {
                    (lang.pick(" ✓ ok", " ✓ 无冲突"), p.green)
                }
            } else if dep.installed {
                (lang.pick(" ✓ installed", " ✓ 已安装"), p.green)
            } else if dep.dependency_type == "required" {
                (lang.pick(" missing", " 缺少"), p.gold)
            } else {
                ("", p.text_faint)
            };
            let row_y = info_area.y.saturating_add(lines.len() as u16);
            if inspectable {
                dep_mouse_rows.push((row_y, inspect_idx));
                inspect_idx += 1;
            }
            let name_budget = w.saturating_sub(24).max(10);
            lines.push(Line::from(vec![
                Span::styled(
                    if is_focused { " ▸ " } else { "   " },
                    Style::default()
                        .fg(if is_focused { p.cyan } else { p.text_faint })
                        .bg(row_bg),
                ),
                Span::styled(
                    format!("[{tag}] "),
                    Style::default()
                        .fg(tag_color)
                        .bg(row_bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    theme::truncate_width(&dep.title, name_budget),
                    Style::default()
                        .fg(if is_focused { p.text } else { p.text_dim })
                        .bg(row_bg)
                        .add_modifier(if is_focused {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(status_str, Style::default().fg(status_color).bg(row_bg)),
            ]));
        }
        if ver.dependencies.len() > max_dep_rows {
            lines.push(Line::from(vec![Span::styled(
                if zh {
                    format!(
                        "   … 另有 {} 个依赖项",
                        ver.dependencies.len() - max_dep_rows
                    )
                } else {
                    format!(
                        "   … +{} more dependencies",
                        ver.dependencies.len() - max_dep_rows
                    )
                },
                Style::default().fg(p.text_faint).bg(p.surface),
            )]));
        }
    }

    // 6. Changelog preview (if vertical space permits)
    let remaining = (info_area.height as usize).saturating_sub(lines.len());
    if remaining >= 2 && !ver.changelog.trim().is_empty() {
        lines.push(Line::from(vec![Span::styled(
            lang.pick("Changelog:", "更新日志:"),
            Style::default()
                .fg(p.text_faint)
                .bg(p.surface)
                .add_modifier(Modifier::BOLD),
        )]));
        for cl in ver
            .changelog
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(remaining.saturating_sub(1).min(3))
        {
            lines.push(Line::from(vec![Span::styled(
                format!("  {}", theme::truncate_width(cl, w.saturating_sub(2))),
                Style::default().fg(p.text_dim).bg(p.surface),
            )]));
        }
    }

    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(p.surface)),
        info_area,
    );
    for (row_y, slot) in dep_mouse_rows {
        if row_y < info_area.y.saturating_add(info_area.height) {
            register_mouse(
                Rect {
                    x: info_area.x,
                    y: row_y,
                    width: info_area.width,
                    height: 1,
                },
                MouseAction::DetailInspectDep(slot),
            );
        }
    }

    // 7. Bottom clickable Action Bar
    if let Some(bar) = action_area {
        frame.render_widget(Block::default().style(Style::default().bg(p.surface)), bar);
        let mut bar_spans: Vec<Span<'static>> = Vec::new();
        let mut bx = bar.x;

        let install_lbl = lang.pick(" Enter Install selected ", " 回车 安装所选 ");
        let install_w = theme::display_width(install_lbl) as u16;
        if bx.saturating_add(install_w) <= bar.x.saturating_add(bar.width) {
            bar_spans.push(Span::styled(
                install_lbl.to_string(),
                Style::default()
                    .fg(p.bg)
                    .bg(p.green)
                    .add_modifier(Modifier::BOLD),
            ));
            register_mouse(
                Rect {
                    x: bx,
                    y: bar.y,
                    width: install_w,
                    height: 1,
                },
                MouseAction::DetailInstallSelected,
            );
            bx = bx.saturating_add(install_w).saturating_add(1);
            bar_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
        }

        if detail.recommended_version_id.is_some() {
            let rec_lbl = lang.pick(" R ★ Recommend ", " R ★ 智能推荐 ");
            let rec_w = theme::display_width(rec_lbl) as u16;
            if bx.saturating_add(rec_w) <= bar.x.saturating_add(bar.width) {
                bar_spans.push(Span::styled(
                    rec_lbl.to_string(),
                    Style::default()
                        .fg(p.bg)
                        .bg(p.gold)
                        .add_modifier(Modifier::BOLD),
                ));
                register_mouse(
                    Rect {
                        x: bx,
                        y: bar.y,
                        width: rec_w,
                        height: 1,
                    },
                    MouseAction::DetailInstallRecommended,
                );
                bx = bx.saturating_add(rec_w).saturating_add(1);
                bar_spans.push(Span::styled(" ", Style::default().bg(p.surface)));
            }
        }

        let extra_hint = lang.pick("o web · r reload", "o 网页 · r 刷新");
        if bx.saturating_add(theme::display_width(extra_hint) as u16)
            <= bar.x.saturating_add(bar.width)
        {
            bar_spans.push(Span::styled(
                extra_hint.to_string(),
                Style::default().fg(p.text_faint).bg(p.surface),
            ));
        }

        frame.render_widget(
            Paragraph::new(Line::from(bar_spans)).style(Style::default().bg(p.surface)),
            bar,
        );
    }
}

// ── small helpers ─────────────────────────────────────────────────

fn kv(label: &str, value: String, color: Color) -> Line<'static> {
    let p = theme::palette();
    Line::from(vec![
        Span::styled(
            theme::pad_width(label, 14),
            Style::default().fg(p.text_faint).bg(p.surface),
        ),
        Span::styled(value, Style::default().fg(color).bg(p.surface)),
    ])
}

fn shorten_loader(value: &str) -> String {
    match value {
        "Fabric" => "Fab".into(),
        "Quilt" => "Qlt".into(),
        "NeoForge" => "Neo".into(),
        "Forge" => "For".into(),
        other => theme::truncate_chars(other, 4),
    }
}

fn short_bytes(size: u64) -> String {
    if size >= 1_048_576 {
        format!("{:.1}M", size as f64 / 1_048_576.0)
    } else if size >= 1024 {
        format!("{:.0}K", size as f64 / 1024.0)
    } else {
        format!("{size}B")
    }
}

fn account_kind_label(lang: Lang, kind: &str) -> &'static str {
    match kind {
        "msa" => lang.pick("MSA", "微软"),
        "yggdrasil" => lang.pick("EXT", "外置"),
        _ => lang.pick("OFFLINE", "离线"),
    }
}

fn short_uuid(uuid: &str) -> String {
    let chars: Vec<char> = uuid.chars().collect();
    if chars.len() > 20 {
        let head: String = chars.iter().take(8).collect();
        let tail: String = chars.iter().rev().take(4).rev().collect();
        format!("{head}…{tail}")
    } else if uuid.is_empty() {
        "unknown".into()
    } else {
        uuid.to_string()
    }
}

fn age_label(lang: Lang, age: Option<Duration>) -> String {
    let Some(age) = age else {
        return lang.pick("unknown", "未知").into();
    };
    let secs = age.as_secs();
    if secs < 120 {
        lang.pick("just now", "刚刚").into()
    } else if secs < 3600 {
        if lang == Lang::Chinese {
            format!("{} 分钟前", secs / 60)
        } else {
            format!("{}m ago", secs / 60)
        }
    } else if secs < 86_400 {
        if lang == Lang::Chinese {
            format!("{} 小时前", secs / 3600)
        } else {
            format!("{}h ago", secs / 3600)
        }
    } else if lang == Lang::Chinese {
        format!("{} 天前", secs / 86_400)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

fn format_num(value: u64) -> String {
    let text = value.to_string();
    let mut out = String::with_capacity(text.len() + text.len() / 3);
    for (index, ch) in text.chars().enumerate() {
        if index > 0 && (text.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn window_offset(selected: usize, len: usize, visible: usize) -> usize {
    if visible == 0 || len <= visible {
        0
    } else {
        selected
            .saturating_sub(visible - 1)
            .min(len.saturating_sub(visible))
    }
}

fn now_f64() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
