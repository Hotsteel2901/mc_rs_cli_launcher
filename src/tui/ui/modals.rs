//! Modal dialogs: Command Palette, help, confirmations, text input,
//! version/loader/instance pickers and the Microsoft login chooser.

use crossterm::event::KeyCode;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap,
};
use ratatui::Frame;

use crate::tui::app::{
    palette_commands, App, CommandPaletteState, DropImportState, Modal, MouseAction, PickerState,
};
use crate::tui::i18n::Lang;
use crate::tui::theme;
use crate::tui::ui::register_mouse;
use crate::tui::ui::widgets::{badge, centered_rect, dim_backdrop, input_line, panel};

pub fn render(frame: &mut Frame, app: &mut App, area: Rect, t: f64) {
    let Some(modal) = app.modal.as_ref() else {
        return;
    };
    let p = theme::palette();
    // Dim the screen beneath the modal so dialogs pop while keeping spatial context.
    dim_backdrop(frame.buffer_mut(), area, p.bg);
    register_mouse(area, MouseAction::CloseModal);
    let lang = app.lang();
    match modal {
        Modal::ClientSetup { client, scroll } => {
            let offset = client_setup(frame, app, client, area, *scroll, t);
            if let Some(Modal::ClientSetup { scroll, .. }) = app.modal.as_mut() {
                *scroll = offset;
            }
        }
        Modal::Help { scroll } => {
            let visible_offset = help(frame, app, area, *scroll, t);
            if let Some(Modal::Help { scroll }) = app.modal.as_mut() {
                *scroll = visible_offset;
            }
        }
        Modal::Confirm {
            title,
            lines,
            action: _,
            danger,
        } => confirm(frame, lang, title, lines, *danger, area, t),
        Modal::Input { .. } => input_modal(frame, lang, modal, area, t),
        Modal::Picker(picker) => picker_modal(frame, lang, picker, area, t),
        Modal::Login { selected } => login(frame, lang, *selected, area, t),
        Modal::CommandPalette(palette) => command_palette(frame, lang, palette, area, t),
        Modal::DropImport(state) => drop_import(frame, lang, state, area, t),
    }
}

fn drop_import(frame: &mut Frame, lang: Lang, state: &DropImportState, area: Rect, t: f64) {
    let p = theme::palette();
    let height = (area.height.saturating_sub(4)).clamp(12, 26);
    let rect = centered_rect(area, 88, 92, height);
    frame.render_widget(Clear, rect);
    let title = if lang == Lang::Chinese {
        format!("拖放导入资产 · {} 个项目", state.assets.len())
    } else {
        format!("DROP IMPORT · {} asset(s)", state.assets.len())
    };
    let block = panel(title, p.green, true, t, p.surface);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    register_mouse(rect, MouseAction::Noop);
    if inner.height < 6 {
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(2),
            Constraint::Length(1),
        ])
        .split(inner);

    let chinese = lang == Lang::Chinese;
    let supported = state.supported_count();
    let summary = if chinese {
        format!(
            " 已识别 {supported}/{} 个可导入资产 · ↑↓ 浏览详情",
            state.assets.len()
        )
    } else {
        format!(
            " Detected {supported}/{} supported Minecraft asset(s) · ↑↓ inspect",
            state.assets.len()
        )
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            summary,
            Style::default().fg(p.text_dim).bg(p.surface),
        )]))
        .style(Style::default().bg(p.surface)),
        rows[0],
    );

    let row_width = rows[1].width as usize;
    let items: Vec<ListItem> = state
        .assets
        .iter()
        .enumerate()
        .map(|(index, asset)| {
            let selected = index == state.selected;
            let row_bg = if selected {
                theme::mix(p.surface, p.green, 0.14)
            } else {
                p.surface
            };
            let badge_color = match &asset.kind {
                crate::asset_import::AssetKind::Modpack(s) => match s.format {
                    crate::modpack::ModpackFormat::CurseForge => p.gold,
                    crate::modpack::ModpackFormat::Modrinth => p.green,
                    _ => p.cyan,
                },
                crate::asset_import::AssetKind::Mod { .. } => p.purple,
                crate::asset_import::AssetKind::Save { .. } => p.lime,
                crate::asset_import::AssetKind::ResourcePack { .. }
                | crate::asset_import::AssetKind::ShaderPack
                | crate::asset_import::AssetKind::DataPack { .. } => p.blue,
                crate::asset_import::AssetKind::Backup { .. } => p.cyan,
                crate::asset_import::AssetKind::Unknown { .. } => p.red,
            };
            let size_text = if asset.size_bytes > 0 {
                format!(" ({})", theme::format_bytes(asset.size_bytes))
            } else {
                String::new()
            };
            let detail = format!(
                "{} · {}",
                asset.kind.label(chinese),
                asset.detail_line(chinese)
            );
            let title_budget = row_width.saturating_sub(22).max(16);
            let line1 = Line::from(vec![
                Span::styled(" ", Style::default().bg(row_bg)),
                badge(
                    theme::pad_width(asset.kind.badge(), 10),
                    badge_color,
                    row_bg,
                ),
                Span::styled(" ", Style::default().bg(row_bg)),
                Span::styled(
                    theme::truncate_width(
                        &format!("{}{size_text}", asset.display_name),
                        title_budget,
                    ),
                    Style::default()
                        .fg(if selected { p.text } else { p.text_dim })
                        .bg(row_bg)
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ]);
            let line2 = Line::from(vec![
                Span::styled("              ", Style::default().bg(row_bg)),
                Span::styled(
                    theme::truncate_width(&detail, row_width.saturating_sub(15).max(12)),
                    Style::default()
                        .fg(if asset.kind.is_supported() {
                            p.text_faint
                        } else {
                            p.red
                        })
                        .bg(row_bg),
                ),
            ]);
            ListItem::new(vec![line1, line2]).style(Style::default().bg(row_bg))
        })
        .collect();

    let list = List::new(items)
        .highlight_symbol("▌")
        .highlight_style(Style::default().bg(theme::mix(p.surface, p.green, 0.14)))
        .style(Style::default().bg(p.surface));
    let visible = (rows[1].height as usize / 2).max(1);
    let offset = window_offset(state.selected, state.assets.len(), visible);
    let mut list_state = ListState::default()
        .with_offset(offset)
        .with_selected(Some(state.selected));
    frame.render_stateful_widget(list, rows[1], &mut list_state);
    let count = visible.min(state.assets.len().saturating_sub(offset));
    for slot in 0..count {
        register_mouse(
            Rect {
                x: rows[1].x,
                y: rows[1].y + (slot * 2) as u16,
                width: rows[1].width,
                height: 2.min(rows[1].height.saturating_sub((slot * 2) as u16)),
            },
            MouseAction::DropImportRow(offset + slot),
        );
    }

    // Options & target instance bar
    let mut opt_lines = Vec::new();
    let target_line = if state.needs_instance() {
        match state.target_instance.as_deref() {
            Some(inst) => Line::from(vec![
                Span::styled(
                    format!(" {} ", lang.pick("Target instance:", "目标实例：")),
                    Style::default().fg(p.text_dim).bg(p.surface),
                ),
                Span::styled(
                    inst.to_string(),
                    Style::default()
                        .fg(p.green)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            None => Line::from(vec![Span::styled(
                format!(
                    " ! {}",
                    lang.pick(
                        "No active instance selected — install/select one to import mods/packs/saves",
                        "未选择活跃实例 — 导入模组/资源包/存档前请先安装或选择实例"
                    )
                ),
                Style::default().fg(p.red).bg(p.surface),
            )]),
        }
    } else {
        Line::from(vec![Span::styled(
            format!(
                " ◆ {}",
                lang.pick(
                    "Modpacks create a new isolated instance automatically",
                    "整合包将自动创建全新独立实例（不覆盖现有实例）"
                )
            ),
            Style::default().fg(p.cyan).bg(p.surface),
        )])
    };
    opt_lines.push(target_line);

    let mut toggle_spans = vec![Span::styled(" ", Style::default().bg(p.surface))];
    let mut x_cursor = rows[2].x + 1;
    let toggle_y = rows[2].y + 1;
    if state.has_modpack() {
        let txt = format!(
            " [l] {}: {} ",
            lang.pick("Auto-install loader", "自动安装加载器"),
            if state.install_loader {
                lang.pick("ON", "开")
            } else {
                lang.pick("OFF", "关")
            }
        );
        let w = theme::display_width(&txt) as u16;
        toggle_spans.push(Span::styled(
            txt,
            Style::default()
                .fg(if state.install_loader {
                    p.bg
                } else {
                    p.text_dim
                })
                .bg(if state.install_loader {
                    p.green
                } else {
                    p.surface_hi
                })
                .add_modifier(Modifier::BOLD),
        ));
        register_mouse(
            Rect {
                x: x_cursor,
                y: toggle_y,
                width: w,
                height: 1,
            },
            MouseAction::DropImportToggleLoader,
        );
        x_cursor = x_cursor.saturating_add(w + 2);
        toggle_spans.push(Span::styled("  ", Style::default().bg(p.surface)));
    }
    if state.has_enableable_pack() {
        let txt = format!(
            " [e] {}: {} ",
            lang.pick("Auto-enable pack", "导入后立即启用"),
            if state.enable_packs {
                lang.pick("ON", "开")
            } else {
                lang.pick("OFF", "关")
            }
        );
        let w = theme::display_width(&txt) as u16;
        toggle_spans.push(Span::styled(
            txt,
            Style::default()
                .fg(if state.enable_packs { p.bg } else { p.text_dim })
                .bg(if state.enable_packs {
                    p.cyan
                } else {
                    p.surface_hi
                })
                .add_modifier(Modifier::BOLD),
        ));
        register_mouse(
            Rect {
                x: x_cursor,
                y: toggle_y,
                width: w,
                height: 1,
            },
            MouseAction::DropImportToggleEnable,
        );
    }
    opt_lines.push(Line::from(toggle_spans));
    frame.render_widget(
        Paragraph::new(opt_lines).style(Style::default().bg(p.surface)),
        rows[2],
    );

    // Confirm / Cancel footer buttons
    let confirm_label = format!(" {} ", lang.pick("Enter · Import Now", "回车 · 立即导入"));
    let cancel_label = format!(" {} ", lang.pick("Esc · Cancel", "Esc · 取消"));
    let confirm_w = theme::display_width(&confirm_label) as u16;
    let cancel_w = theme::display_width(&cancel_label) as u16;
    let total_w = confirm_w + 2 + cancel_w;
    let start_x = rows[3]
        .x
        .saturating_add(rows[3].width.saturating_sub(total_w) / 2);
    let can_import = supported > 0 && (!state.needs_instance() || state.target_instance.is_some());
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                confirm_label,
                Style::default()
                    .fg(if can_import { p.bg } else { p.text_faint })
                    .bg(if can_import { p.green } else { p.surface_hi })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ", Style::default().bg(p.surface)),
            Span::styled(cancel_label, Style::default().fg(p.text).bg(p.surface_hi)),
        ]))
        .alignment(Alignment::Center)
        .style(Style::default().bg(p.surface)),
        rows[3],
    );
    register_mouse(
        Rect {
            x: start_x,
            y: rows[3].y,
            width: confirm_w,
            height: 1,
        },
        MouseAction::DropImportConfirm,
    );
    register_mouse(
        Rect {
            x: start_x.saturating_add(confirm_w + 2),
            y: rows[3].y,
            width: cancel_w,
            height: 1,
        },
        MouseAction::ConfirmNo,
    );
}

fn command_palette(
    frame: &mut Frame,
    lang: Lang,
    palette: &CommandPaletteState,
    area: Rect,
    t: f64,
) {
    let p = theme::palette();
    let height = (area.height.saturating_sub(4)).clamp(12, 26);
    let rect = centered_rect(area, 88, 86, height);
    frame.render_widget(Clear, rect);
    let block = panel(
        lang.pick("COMMAND PALETTE · Ctrl+P / :", "命令面板 · Ctrl+P / :"),
        p.cyan,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    register_mouse(rect, MouseAction::Noop);
    if inner.height < 6 {
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .split(inner);

    let search_line = Line::from(
        std::iter::once(Span::styled(
            " ⌘ ",
            Style::default()
                .fg(p.cyan)
                .bg(p.surface_alt)
                .add_modifier(Modifier::BOLD),
        ))
        .chain(
            input_line(
                &palette.input,
                rows[0].width.saturating_sub(4),
                true,
                t,
                p.surface_alt,
                lang.pick(
                    "Type a command (e.g. play, speedtest, theme, mode, java)…",
                    "输入命令（如 play / 测速 / 主题 / 模式 / java / 修复）…",
                ),
            )
            .spans,
        )
        .collect::<Vec<_>>(),
    );
    frame.render_widget(
        Paragraph::new(search_line).style(Style::default().bg(p.surface_alt)),
        rows[0],
    );

    let commands = palette_commands(lang);
    let count_text = if palette.filtered.is_empty() {
        format!(" {}", lang.pick("No matching commands", "没有匹配的命令"))
    } else if lang == Lang::Chinese {
        format!(" {} 条命令 · ↑↓ 选择 · 回车执行", palette.filtered.len())
    } else {
        format!(
            " {} command(s) · ↑↓ select · enter run",
            palette.filtered.len()
        )
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            count_text,
            Style::default().fg(p.text_faint).bg(p.surface),
        )]))
        .style(Style::default().bg(p.surface)),
        rows[1],
    );

    if palette.filtered.is_empty() {
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(vec![Span::styled(
                    lang.pick("No commands match your filter.", "没有符合筛选条件的命令。"),
                    Style::default()
                        .fg(p.text_dim)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                )]),
            ])
            .alignment(Alignment::Center)
            .style(Style::default().bg(p.surface)),
            rows[2],
        );
    } else {
        let row_width = rows[2].width as usize;
        let items: Vec<ListItem> = palette
            .filtered
            .iter()
            .enumerate()
            .filter_map(|(slot, cmd_index)| {
                let cmd = commands.get(*cmd_index)?;
                let selected = slot == palette.selected;
                let row_bg = if selected {
                    theme::mix(p.surface, p.cyan, 0.16)
                } else {
                    p.surface
                };
                let cat_color = match cmd.id {
                    id if id.starts_with("play") || id.starts_with("download") => p.green,
                    id if id.starts_with("tool-") || id.starts_with("install-java") => p.gold,
                    id if id.starts_with("search-") => p.purple,
                    id if id.starts_with("mode-")
                        || id.starts_with("theme-")
                        || id.starts_with("auto-") =>
                    {
                        p.cyan
                    }
                    _ => p.blue,
                };
                let shortcut_len = if cmd.shortcut.is_empty() {
                    0
                } else {
                    cmd.shortcut.chars().count() + 4
                };
                let title_budget = row_width.saturating_sub(14 + shortcut_len).max(12);
                let mut spans = vec![
                    Span::styled(" ", Style::default().bg(row_bg)),
                    badge(theme::pad_width(cmd.category, 6), cat_color, row_bg),
                    Span::styled(" ", Style::default().bg(row_bg)),
                    Span::styled(
                        theme::truncate_width(cmd.title, title_budget),
                        Style::default()
                            .fg(if selected { p.text } else { p.text_dim })
                            .bg(row_bg)
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ];
                if !cmd.shortcut.is_empty() {
                    spans.push(Span::styled("  ", Style::default().bg(row_bg)));
                    spans.push(Span::styled(
                        format!(" {} ", cmd.shortcut),
                        Style::default()
                            .fg(p.text_dim)
                            .bg(p.surface_hi)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                Some(ListItem::new(Line::from(spans)).style(Style::default().bg(row_bg)))
            })
            .collect();

        let list = List::new(items)
            .highlight_symbol("▌")
            .highlight_style(Style::default().bg(theme::mix(p.surface, p.cyan, 0.16)))
            .style(Style::default().bg(p.surface));
        let visible = rows[2].height as usize;
        let offset = window_offset(palette.selected, palette.filtered.len(), visible);
        let mut state = ListState::default()
            .with_offset(offset)
            .with_selected(Some(palette.selected));
        frame.render_stateful_widget(list, rows[2], &mut state);
        let count = visible.min(palette.filtered.len().saturating_sub(offset));
        for slot in 0..count {
            register_mouse(
                Rect {
                    x: rows[2].x,
                    y: rows[2].y + slot as u16,
                    width: rows[2].width,
                    height: 1,
                },
                MouseAction::PaletteRow(offset + slot),
            );
        }
    }

    let detail_hint = palette
        .selected_command(lang)
        .filter(|cmd| !cmd.hint.is_empty())
        .map(|cmd| format!(" ◆ {}", cmd.hint))
        .unwrap_or_else(|| {
            format!(
                " {}",
                lang.pick(
                    "enter run · esc close · double-click item",
                    "回车执行 · esc 关闭 · 双击项目执行"
                )
            )
        });
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            theme::truncate_width(&detail_hint, rows[3].width as usize),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]))
        .style(Style::default().bg(p.surface)),
        rows[3],
    );
}

fn help(frame: &mut Frame, app: &App, area: Rect, scroll: usize, t: f64) -> usize {
    let p = theme::palette();
    let rect = centered_rect(area, 90, 92, area.height.saturating_sub(4).min(32));
    frame.render_widget(Clear, rect);
    let lang = app.lang();
    let block = panel(
        lang.pick("HELP · Hot-RS-Launcher", "帮助 · Hot-RS-Launcher"),
        p.green,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    register_mouse(rect, MouseAction::Noop);
    let lines = wrap_help(help_lines(app), inner.width as usize);
    let content_height = inner.height.saturating_sub(1) as usize;
    let max_scroll = lines.len().saturating_sub(content_height);
    let scroll = scroll.min(max_scroll);
    let visible: Vec<Line> = lines
        .into_iter()
        .skip(scroll)
        .take(content_height)
        .collect();
    frame.render_widget(
        Paragraph::new(visible).style(Style::default().bg(p.surface)),
        Rect {
            x: inner.x,
            y: inner.y,
            width: inner.width,
            height: content_height as u16,
        },
    );
    if inner.height > 0 {
        let footer = Rect {
            x: inner.x,
            y: inner.y + inner.height.saturating_sub(1),
            width: inner.width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                format!(
                    " {}/{}  ·  ↑↓ {}  ·  esc {}",
                    (scroll + 1).min(max_scroll + 1),
                    max_scroll + 1,
                    app.lang().pick("scroll", "滚动"),
                    app.lang().pick("close", "关闭")
                ),
                Style::default().fg(p.text_faint).bg(p.surface),
            )]))
            .alignment(Alignment::Right),
            footer,
        );
    }
    scroll
}

/// Wrap styled help by terminal cells (not bytes or scalar values). Scroll
/// offsets must count the resulting rows, including all CJK continuations.
fn wrap_help(lines: Vec<Line<'static>>, width: usize) -> Vec<Line<'static>> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut result = Vec::new();
    for line in lines {
        if width < 4 || line.width() <= width {
            result.push(line);
            continue;
        }
        let mut used = 0;
        let mut out = Line::default();
        for span in line.spans {
            let mut part = String::new();
            for grapheme in span.content.graphemes(true) {
                let cells = theme::display_width(grapheme);
                if used + cells > width {
                    if !part.is_empty() {
                        out.push_span(Span::styled(std::mem::take(&mut part), span.style));
                    }
                    result.push(out);
                    out = Line::from("  ");
                    used = 2;
                }
                part.push_str(grapheme);
                used += cells;
            }
            if !part.is_empty() {
                out.push_span(Span::styled(part, span.style));
            }
        }
        result.push(out);
    }
    result
}

fn help_lines(app: &App) -> Vec<Line<'static>> {
    let p = theme::palette();
    let lang = app.lang();
    let tr = |en: &'static str, zh: &'static str| lang.pick(en, zh);
    let key = |text: &str| {
        Span::styled(
            format!(" {text} "),
            Style::default()
                .fg(p.text)
                .bg(p.surface_hi)
                .add_modifier(Modifier::BOLD),
        )
    };
    let desc = |text: &str| {
        Span::styled(
            format!(" {text}"),
            Style::default().fg(p.text_dim).bg(p.surface),
        )
    };
    let section = |text: &str| {
        Line::from(vec![
            Span::styled("◆ ", Style::default().fg(p.green).bg(p.surface)),
            Span::styled(
                text.to_string(),
                Style::default()
                    .fg(p.green)
                    .bg(p.surface)
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    };
    vec![
        Line::from(theme::gradient_text_bg(
            tr(
                "Hot-RS-Launcher  ·  CLI-ONLY terminal frontend",
                "Hot-RS-Launcher  ·  纯终端 CLI-ONLY 界面",
            ),
            p.green,
            p.cyan,
            p.surface,
            0.0,
            true,
        )),
        Line::from(vec![Span::styled(
            tr(
                "The CLI remains the primary interface. Every TUI action reuses the exact CLI core.",
                "CLI 仍是主要接口，TUI 的每项操作均直接复用同一份 CLI 核心。",
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]),
        Line::from(""),
        section(tr("GLOBAL", "全局")),
        Line::from(vec![
            key("ctrl+p / :"),
            desc(tr("open Command Palette (fuzzy search all actions)", "打开命令面板（模糊搜索所有命令）")),
        ]),
        Line::from(vec![key("tab / shift+tab"), desc(tr("switch screen", "切换界面"))]),
        Line::from(vec![
            key("1 … 9"),
            desc(tr("jump to any screen directly (9 = Tools)", "直接跳转到任意界面（9 = 工具维护）")),
        ]),
        Line::from(vec![
            key("drag & drop"),
            desc(tr(
                "drop .zip/.mrpack modpacks, .jar mods, saves or packs onto terminal",
                "直接拖放 .zip/.mrpack 整合包、.jar 模组、存档、资源包或光影包到终端窗口",
            )),
        ]),
        Line::from(vec![key("F6/F7/F8"),desc(tr("select instance / launch settings / game options","选择实例 / 实例启动设置 / 游戏选项"))]),
        Line::from(vec![key("F2"),desc(tr("all actions · F3 options · Tab complete · F10 review","全部操作 · F3 切换参数 · Tab 补全 · F10 预览"))]),
        Line::from(vec![key("? / F1"), desc(tr("help · Home/End jump", "帮助 · Home/End 跳转首尾"))]),
        Line::from(vec![key("C"), desc(tr("CurseForge · Home / Mods / Content","CurseForge · 概览 / 模组 / 内容"))]),
        Line::from(vec![key("5 → y / Y"), desc(tr("bind / unbind instance login","绑定 / 解绑实例外置账号"))]),
        Line::from(vec![key("F5"), desc(tr("retry failed version download","重试失败的版本下载"))]),
        Line::from(vec![key("j"), desc(tr("show or hide the download/job panel", "显示/隐藏下载与任务面板"))]),
        Line::from(vec![key("c"), desc(tr("cancel a running task", "取消正在运行的任务"))]),
        Line::from(vec![
            key("esc"),
            desc(tr("back to dashboard / dismiss a finished job", "返回概览 / 关闭已完成任务")),
        ]),
        Line::from(vec![
            key("q / ctrl+c"),
            desc(tr("quit safely (terminal is restored)", "安全退出（自动恢复终端）")),
        ]),
        Line::from(""),
        section(tr("DASHBOARD", "概览")),
        Line::from(vec![key("enter / p"), desc(tr("play the active instance", "启动活跃实例"))]),
        Line::from(vec![
            key("n"),
            desc(tr("browse and download Minecraft versions", "浏览并下载 Minecraft 版本")),
        ]),
        Line::from(vec![
            key("i"),
            desc(tr("select or install Fabric / Quilt / Forge / NeoForge", "选择或安装 Fabric / Quilt / Forge / NeoForge")),
        ]),
        Line::from(vec![key("s"), desc(tr("search Modrinth", "搜索 Modrinth"))]),
        Line::from(vec![key("a"), desc(tr("accounts", "账号"))]),
        Line::from(vec![
            key("t / d"),
            desc(tr("mirror speedtest / environment doctor", "镜像测速 / 环境诊断")),
        ]),
        Line::from(vec![
            key("P / L / U"),
            desc(tr("server ping / game logs / disk stats", "服务器测速 / 游戏日志 / 磁盘统计")),
        ]),
        Line::from(""),
        section(tr("VERSIONS", "版本与实例")),
        Line::from(vec![key("↑ / ↓"), desc(tr("choose a version", "选择版本"))]),
        Line::from(vec![key("f"), desc(tr("inline filter instances by name/loader", "本地即时筛选实例"))]),
        Line::from(vec![key("enter"), desc(tr("play the selected version", "启动所选版本"))]),
        Line::from(vec![key("v"), desc(tr("make it the active instance", "设为活跃实例"))]),
        Line::from(vec![key("o"), desc(tr("edit Minecraft options.txt / apply FPS presets", "编辑 options.txt / 一键性能画质预设"))]),
        Line::from(vec![key("L"), desc(tr("view latest.log for selected instance", "查看所选实例游戏日志"))]),
        Line::from(vec![key("i"), desc(tr("select or install a mod loader", "选择或安装加载器"))]),
        Line::from(vec![key("n"), desc(tr("download another version", "下载其他版本"))]),
        Line::from(vec![
            key("K"),
            desc(tr("per-instance overrides (RAM / server / fullscreen / notes)", "实例独立配置覆盖（内存 / 进服 / 全屏 / 备注）")),
        ]),
        Line::from(vec![
            key("I / e"),
            desc(tr(
                "import (.mrpack / .zip) or export (.mrpack) modpack",
                "导入（.mrpack / 传统 .zip）或导出（.mrpack）整合包",
            )),
        ]),
        Line::from(vec![key("B"), desc(tr("backup selected instance", "备份所选实例"))]),
        Line::from(vec![key("R / c"), desc(tr("rename / copy instance", "重命名 / 复制实例"))]),
        Line::from(vec![key("d"), desc(tr("delete selected instance", "删除所选实例"))]),
        Line::from(""),
        section(tr("MODS", "模组")),
        Line::from(vec![key("space"), desc(tr("enable / disable the selected jar", "启用/禁用所选 JAR"))]),
        Line::from(vec![key("f"), desc(tr("inline filter local mods by name/id/author", "本地即时筛选模组"))]),
        Line::from(vec![key("E / D"), desc(tr("enable all / disable all mods in active instance", "批量启用 / 禁用当前实例全部模组"))]),
        Line::from(vec![key("x"), desc(tr("uninstall after confirmation", "确认后卸载"))]),
        Line::from(vec![key("s / /"), desc(tr("browse or search Modrinth", "浏览或搜索 Modrinth"))]),
        Line::from(vec![key("O"), desc(tr("install recommended optimization mods", "安装推荐优化模组"))]),
        Line::from(vec![key("u / U"), desc(tr("check / apply Modrinth updates", "检查 / 应用 Modrinth 更新"))]),
        Line::from(""),
        section(tr("RESOURCE SEARCH & DETAIL PAGE", "资源搜索与详情页")),
        Line::from(vec![key("t / T"), desc(tr("switch Mods / Resource Packs / Shaders / Data Packs / Modpacks", "切换模组 / 资源包 / 光影 / 数据包 / 整合包"))]),
        Line::from(vec![key("enter / →"), desc(tr("open project detail page with version picker & smart recommend", "进入资源详情页（版本选择、依赖列出与智能推荐）"))]),
        Line::from(vec![key("I"), desc(tr("quick install latest compatible version from search list", "在搜索列表中直接快捷安装"))]),
        Line::from(vec![key("m / l / c / s / a"), desc(tr("inside detail: filter MC / loader / channel / sort / compat-only", "详情页内：筛选 MC / 加载器 / 发布通道 / 排序 / 仅适配"))]),
        Line::from(vec![key("enter / R"), desc(tr("inside detail: install selected / ★ smart-recommended version", "详情页内：安装所选版本 / ★ 智能推荐版本"))]),
        Line::from(vec![key("d / g / esc"), desc(tr("inside detail: cycle dep / drill into dep detail / go back", "详情页内：切换依赖 / 跳转依赖详情页 / 返回上一级"))]),
        Line::from(""),
        section(tr("ACCOUNTS (5)","账号 (5)")),
        Line::from(vec![key("m / i"),desc(tr("Microsoft sign-in / local client ID setup","Microsoft 登录 / 配置本目录的客户端 ID"))]),
        Line::from(vec![key("a / d"),desc(tr("add an offline profile / set default","添加离线档案 / 设为默认"))]),
        Line::from(vec![key("y / Y"),desc(tr("bind / unbind an external account for this instance","为当前实例绑定 / 解绑外置账号"))]),
        Line::from(""),
        section(tr("ACTIVITY LOG (7)", "活动日志 (7)")),
        Line::from(vec![key("/ / e"), desc(tr("filter text / cycle severity (All / Warn+ / Error)", "文本筛选 / 切换级别（全部 / 警告+ / 仅错误）"))]),
        Line::from(vec![key("f / w"), desc(tr("pause-follow / export to launcher_activity.log", "暂停跟随 / 导出日志到文件"))]),
        Line::from(""),
        section(tr("TOOLS & MAINTENANCE (9)", "工具与维护 (9)")),
        Line::from(vec![key("enter"), desc(tr("run selected tool", "运行当前选中的工具"))]),
        Line::from(vec![key("d"), desc(tr("run environment Doctor", "运行环境诊断 (Doctor)"))]),
        Line::from(vec![key("t / a"), desc(tr("run mirror Speedtest / apply recommended", "运行镜像测速 / 应用推荐镜像"))]),
        Line::from(vec![key("r / R"), desc(tr("quick repair / deep SHA-1 repair", "快速修复 / 深度 SHA-1 校验修复"))]),
        Line::from(vec![key("p / y"), desc(tr("scan unused cache / confirm prune", "扫描冗余缓存 / 确认清理"))]),
        Line::from(vec![key("c"), desc(tr("analyze latest crash report", "分析最近一次崩溃报告"))]),
        Line::from(vec![key("S / P / +"), desc(tr("ping all servers / ad-hoc ping / add bookmark", "并发测服 / 临时测服 / 添加书签"))]),
        Line::from(vec![key("L / e"), desc(tr("view instance latest.log / toggle errors only", "查看实例游戏日志 / 仅看错误"))]),
        Line::from(vec![key("u"), desc(tr("scan disk usage & playtime stats", "扫描磁盘占用与游玩统计"))]),
        Line::from(""),
        section(tr("SETTINGS", "设置")),
        Line::from(vec![key("↑ / ↓"), desc(tr("choose a preference", "选择偏好项"))]),
        Line::from(vec![key("← / →"), desc(tr("adjust value (theme, UX mode, RAM, speed cap…)", "调整数值（主题、体验模式、内存、限速等）"))]),
        Line::from(vec![key("a"), desc(tr("apply smart host-recommended RAM", "应用本机智能推荐内存"))]),
        Line::from(vec![key("R"), desc(tr("restore defaults", "恢复默认值"))]),
        Line::from(""),
        section(tr("FILES", "文件")),
        Line::from(vec![Span::styled(
            format!(
                " {}  {}",
                tr("game dir", "游戏目录"),
                app.game_dir.display()
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]),
        Line::from(vec![Span::styled(
            format!(
                " {}    {}",
                tr("config", "配置"),
                crate::tui::config::Settings::path(&app.game_dir).display()
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]),
        Line::from(""),
        Line::from(vec![Span::styled(
            tr(
                "Downloads verify SHA-1 inline and publish atomically; the UI never bypasses those checks.",
                "所有下载均流式校验 SHA-1 并原子落盘；界面绝不绕过安全校验。",
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]),
    ]
}

fn confirm(
    frame: &mut Frame,
    lang: Lang,
    title: &str,
    lines: &[String],
    danger: bool,
    area: Rect,
    t: f64,
) {
    let p = theme::palette();
    let width = area.width.saturating_sub(8).min(68);
    let height = (lines.len() as u16 + 7).min(area.height);
    let rect = centered_rect(area, 90, width, height);
    frame.render_widget(Clear, rect);
    let color = if danger { p.red } else { p.gold };
    let block = panel(title.to_string(), color, true, t, p.surface);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    register_mouse(rect, MouseAction::Noop);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(2)])
        .split(inner);
    if rows[1].height > 0 {
        let half = rows[1].width / 2;
        register_mouse(
            Rect {
                x: rows[1].x,
                y: rows[1].y,
                width: half,
                height: rows[1].height,
            },
            MouseAction::ConfirmYes,
        );
        register_mouse(
            Rect {
                x: rows[1].x + half,
                y: rows[1].y,
                width: rows[1].width - half,
                height: rows[1].height,
            },
            MouseAction::ConfirmNo,
        );
    }
    let mut content = Vec::new();
    for line in lines {
        content.push(Line::from(vec![Span::styled(
            line.clone(),
            Style::default().fg(p.text_dim).bg(p.surface),
        )]));
    }
    frame.render_widget(
        Paragraph::new(content)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
        rows[0],
    );
    if rows[1].height > 0 {
        let buttons = Line::from(vec![
            Span::styled(
                " [y] ",
                Style::default()
                    .fg(p.bg)
                    .bg(color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                if lang == Lang::Chinese {
                    " 确认   "
                } else {
                    " confirm   "
                },
                Style::default().fg(p.text_dim).bg(p.surface),
            ),
            Span::styled(
                " [n] ",
                Style::default()
                    .fg(p.text)
                    .bg(p.surface_hi)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                lang.pick(" cancel", " 取消"),
                Style::default().fg(p.text_dim).bg(p.surface),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(buttons)
                .alignment(Alignment::Center)
                .style(Style::default().bg(p.surface)),
            rows[1],
        );
    }
}

fn input_modal(frame: &mut Frame, lang: Lang, modal: &Modal, area: Rect, t: f64) {
    let Modal::Input {
        title,
        hint,
        input,
        error,
        action,
    } = modal
    else {
        return;
    };
    let p = theme::palette();
    let error = error.as_deref();
    let rect = centered_rect(area, 88, 68, 9);
    frame.render_widget(Clear, rect);
    let block = panel(title.to_string(), p.green, true, t, p.surface);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    register_mouse(rect, MouseAction::Noop);
    if inner.height < 3 {
        return;
    }
    let input_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme::mix(p.green, p.border_hi, 0.4)))
        .style(Style::default().bg(p.surface_alt));
    let input_rect = Rect {
        x: inner.x,
        y: inner.y + 1,
        width: inner.width,
        height: 3.min(inner.height.saturating_sub(1)),
    };
    let input_inner = input_block.inner(input_rect);
    frame.render_widget(input_block, input_rect);
    if input_inner.height > 0 {
        let masked;
        let shown = if *action == crate::tui::app::InputAction::MicrosoftClient {
            masked = input.masked();
            &masked
        } else {
            input
        };
        let line = input_line(
            shown,
            input_inner.width.saturating_sub(2),
            true,
            t,
            p.surface_alt,
            "",
        );
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(p.surface_alt)),
            Rect {
                x: input_inner.x + 1,
                y: input_inner.y,
                width: input_inner.width.saturating_sub(2),
                height: 1,
            },
        );
    }
    let mut footer = vec![Line::from(vec![Span::styled(
        theme::truncate_width(hint, inner.width as usize),
        Style::default().fg(p.text_faint).bg(p.surface),
    )])];
    if let Some(error) = error {
        footer.push(Line::from(vec![Span::styled(
            format!(
                "✕ {}",
                theme::truncate_width(error, inner.width.saturating_sub(3) as usize)
            ),
            Style::default().fg(p.red).bg(p.surface),
        )]));
    } else {
        footer.push(Line::from(vec![Span::styled(
            lang.pick("enter save · esc cancel", "回车保存 · esc 取消"),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]));
    }
    let y = inner.y + 5;
    if y < inner.y + inner.height {
        frame.render_widget(
            Paragraph::new(footer).style(Style::default().bg(p.surface)),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: (inner.y + inner.height - y).min(2),
            },
        );
    }
}

fn picker_modal(frame: &mut Frame, lang: Lang, picker: &PickerState, area: Rect, t: f64) {
    let p = theme::palette();
    let desired = (picker.items.len() as u16 + 8).clamp(12, 30);
    let rect = centered_rect(area, 94, 96, desired.min(area.height.saturating_sub(4)));
    frame.render_widget(Clear, rect);
    let block = panel(picker.title.clone(), p.cyan, true, t, p.surface);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    register_mouse(rect, MouseAction::Noop);
    if inner.height < 6 {
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .split(inner);

    let filter = Line::from(
        std::iter::once(Span::styled(
            " ⌕ ",
            Style::default()
                .fg(p.cyan)
                .bg(p.surface_alt)
                .add_modifier(Modifier::BOLD),
        ))
        .chain(
            input_line(
                &picker.input,
                rows[0].width.saturating_sub(3),
                true,
                t,
                p.surface_alt,
                lang.pick("type to filter…", "输入以筛选…"),
            )
            .spans,
        )
        .collect::<Vec<_>>(),
    );
    frame.render_widget(
        Paragraph::new(filter).style(Style::default().bg(p.surface_alt)),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            if picker.loading {
                format!(
                    " {} loading remote list…",
                    theme::spinner((t * 10.0) as u64)
                )
            } else if picker.filtered.is_empty() {
                format!(" {}", lang.pick("no matches", "无匹配"))
            } else {
                format!(" {} {}", picker.filtered.len(), lang.pick("item(s)", "项"))
            },
            Style::default().fg(p.text_faint).bg(p.surface),
        )]))
        .style(Style::default().bg(p.surface)),
        rows[1],
    );

    if let Some(error) = picker.error.as_ref() {
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(vec![Span::styled(
                    lang.pick(
                        "✕  Could not load remote versions",
                        "✕  无法加载远程版本列表",
                    ),
                    Style::default()
                        .fg(p.red)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                )]),
                Line::from(""),
                Line::from(vec![Span::styled(
                    theme::truncate_chars(error, rows[2].width as usize),
                    Style::default().fg(p.text_dim).bg(p.surface),
                )]),
                Line::from(""),
                Line::from(vec![Span::styled(
                    lang.pick("r retry · esc close", "r 重试 · esc 关闭"),
                    Style::default().fg(p.text_faint).bg(p.surface),
                )]),
            ])
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(p.surface)),
            rows[2],
        );
    } else if picker.loading && picker.items.is_empty() {
        let mut lines = Vec::new();
        for index in 0..(rows[2].height as usize).min(8) {
            let shimmer = theme::pulse(t * 1.5 + index as f64 * 0.45, 2.4);
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {} ", theme::spinner((t * 10.0) as u64 + index as u64)),
                    Style::default().fg(p.cyan).bg(p.surface),
                ),
                Span::styled(
                    "░".repeat(rows[2].width.saturating_sub(4) as usize),
                    Style::default()
                        .fg(theme::mix(p.surface, p.cyan, 0.14 + shimmer * 0.25))
                        .bg(p.surface),
                ),
            ]));
        }
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().bg(p.surface)),
            rows[2],
        );
    } else if picker.filtered.is_empty() {
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(vec![Span::styled(
                    lang.pick("No versions match the filter.", "没有符合筛选条件的版本。"),
                    Style::default()
                        .fg(p.text_dim)
                        .bg(p.surface)
                        .add_modifier(Modifier::BOLD),
                )]),
                Line::from(vec![Span::styled(
                    lang.pick("Backspace to widen the filter.", "退格键放宽筛选条件。"),
                    Style::default().fg(p.text_faint).bg(p.surface),
                )]),
            ])
            .alignment(Alignment::Center)
            .style(Style::default().bg(p.surface)),
            rows[2],
        );
    } else {
        let items: Vec<ListItem> = picker
            .filtered
            .iter()
            .filter_map(|index| picker.items.get(*index))
            .map(|item| {
                let tag_color = match item.tag.as_str() {
                    "release" | "preset" => p.green,
                    "snapshot" | "custom" | "toggle" => p.gold,
                    "installed" | "active" | "edit" => p.cyan,
                    _ => p.text_faint,
                };
                let tag_text = match item.tag.as_str() {
                    "release" => lang.pick("release", "正式版"),
                    "snapshot" => lang.pick("snapshot", "快照"),
                    "installed" => lang.pick("installed", "已安装"),
                    "active" => lang.pick("active", "当前"),
                    "new" => lang.pick("install new", "安装"),
                    "custom" => lang.pick("custom", "自定义"),
                    "preset" => lang.pick("preset", "预设"),
                    "edit" => lang.pick("edit", "编辑"),
                    "toggle" => lang.pick("toggle", "切换"),
                    other => other,
                };
                let inner_width = rows[2].width as usize;
                let label_width = if inner_width < 60 { 16 } else { 24 };
                let meta_width = inner_width.saturating_sub(27 + label_width).clamp(6, 36);
                let mut spans = vec![
                    Span::styled(" ◆ ", Style::default().fg(tag_color).bg(p.surface)),
                    Span::styled(
                        theme::fit_width(&item.label, label_width),
                        Style::default()
                            .fg(p.text)
                            .bg(p.surface)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(" {}", theme::fit_width(&item.meta, meta_width)),
                        Style::default().fg(p.text_faint).bg(p.surface),
                    ),
                ];
                if !item.tag.is_empty() {
                    spans.push(Span::styled(
                        format!(" {tag_text} "),
                        Style::default()
                            .fg(tag_color)
                            .bg(theme::mix(p.surface, tag_color, 0.18)),
                    ));
                }
                if item.installed
                    && item.tag != "installed"
                    && item.tag != "active"
                    && item.tag != "custom"
                {
                    spans.push(Span::styled(
                        if lang == Lang::Chinese {
                            " ✓ 已安装 "
                        } else {
                            " ✓ installed "
                        },
                        Style::default()
                            .fg(p.green)
                            .bg(theme::mix(p.surface, p.green, 0.16)),
                    ));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();
        let list = List::new(items)
            .highlight_symbol("▌")
            .highlight_style(
                Style::default()
                    .bg(theme::mix(p.surface, p.cyan, 0.16))
                    .fg(p.text),
            )
            .style(Style::default().bg(p.surface));
        let visible = rows[2].height as usize;
        let offset = window_offset(picker.selected, picker.filtered.len(), visible);
        let mut state = ListState::default()
            .with_offset(offset)
            .with_selected(Some(picker.selected));
        frame.render_stateful_widget(list, rows[2], &mut state);
        let count = visible.min(picker.filtered.len().saturating_sub(offset));
        for slot in 0..count {
            register_mouse(
                Rect {
                    x: rows[2].x,
                    y: rows[2].y + slot as u16,
                    width: rows[2].width,
                    height: 1,
                },
                MouseAction::PickerRow(offset + slot),
            );
        }
    }

    let hint_text = picker.hint.clone();
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            format!(" {}", hint_text),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]))
        .style(Style::default().bg(p.surface)),
        rows[3],
    );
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

fn client_setup(
    frame: &mut Frame,
    app: &App,
    client: &crate::auth::client::Client,
    area: Rect,
    scroll: usize,
    t: f64,
) -> usize {
    use crate::{auth::client::Source, ms_setup};
    let lang = app.lang();
    let p = theme::palette();
    let rect = centered_rect(area, 96, 76, area.height.saturating_sub(2).min(26));
    frame.render_widget(Clear, rect);
    let block = panel(
        lang.pick("Microsoft · client setup", "Microsoft · 客户端设置"),
        p.cyan,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    register_mouse(rect, MouseAction::Noop);
    if inner.height < 5 {
        return 0;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);
    let accent = if client.valid() { p.green } else { p.gold };
    frame.render_widget(
        Paragraph::new(ms_setup::status(client, lang))
            .style(Style::default().fg(accent).add_modifier(Modifier::BOLD)),
        rows[0],
    );
    let mut guide = ms_setup::guide(client, lang);
    if app
        .current_account()
        .is_some_and(|a| a.needs_microsoft_refresh())
    {
        guide.insert(
            0,
            lang.pick(
                "Session renewal: restore the original app ID.",
                "会话需续期，请恢复原应用 ID 后重试启动。",
            ),
        );
        guide.insert(
            1,
            lang.pick(
                "Changed apps? Press m to sign in again.",
                "若已更换应用，请配置后按 m 重新登录。",
            ),
        );
    }
    let raw = guide
        .into_iter()
        .map(|txt| {
            let fg = if txt.starts_with("https://")
                || txt.starts_with("set ")
                || txt.starts_with("hot-rs")
            {
                p.cyan
            } else {
                p.text
            };
            Line::styled(txt, Style::default().fg(fg))
        })
        .collect();
    let lines = wrap_help(raw, inner.width as usize);
    let height = rows[1].height as usize;
    let total = lines.len();
    let start = scroll.min(total.saturating_sub(height));
    let shown = lines
        .into_iter()
        .skip(start)
        .take(height)
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(shown), rows[1]);
    let mut actions = vec![];
    if client.valid() {
        actions.push((KeyCode::Char('m'), lang.pick("m Sign in", "m 登录")));
    }
    if client.source != Source::Environment {
        actions.push((KeyCode::Enter, lang.pick("Enter Set ID", "回车 设置 ID")));
    }
    if client.saved {
        actions.push((KeyCode::Char('x'), lang.pick("x Clear local", "x 清本地")));
    }
    if actions.is_empty() {
        frame.render_widget(
            Paragraph::new(lang.pick(
                "Edit the environment and restart.",
                "请先修改环境变量并重启。",
            ))
            .style(Style::default().fg(p.gold)),
            rows[2],
        );
    }
    for (row, choices) in [
        (rows[2], actions),
        (
            rows[3],
            vec![
                (KeyCode::Char('a'), lang.pick("a Offline", "a 离线档案")),
                (KeyCode::Esc, lang.pick("Esc Close", "Esc 关闭")),
            ],
        ),
    ] {
        let mut x = row.x;
        for (key, label) in choices {
            let width = theme::display_width(label) as u16;
            let hit = Rect { x, width, ..row }.intersection(row);
            frame.render_widget(
                Paragraph::new(label).style(
                    Style::default()
                        .fg(p.cyan)
                        .bg(p.surface_hi)
                        .add_modifier(Modifier::BOLD),
                ),
                hit,
            );
            register_mouse(hit, MouseAction::ClientKey(key));
            x = x.saturating_add(width + 2);
        }
    }
    let footer = format!(
        "{}–{} / {}  ↑↓ {}  Home/End",
        start + 1,
        (start + height).min(total),
        total,
        lang.pick("scroll", "滚动")
    );
    frame.render_widget(
        Paragraph::new(footer).style(Style::default().fg(p.text_dim)),
        rows[4],
    );
    start
}

fn login(frame: &mut Frame, lang: Lang, selected: usize, area: Rect, t: f64) {
    let p = theme::palette();
    let rect = centered_rect(area, 92, 72, 16);
    frame.render_widget(Clear, rect);
    let block = panel(
        lang.pick("MICROSOFT LOGIN", "Microsoft 登录"),
        p.cyan,
        true,
        t,
        p.surface,
    );
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    register_mouse(rect, MouseAction::Noop);
    if inner.height < 8 {
        return;
    }
    let options = [
        (
            lang.pick("Browser", "浏览器"),
            lang.pick(
                "Opens your default browser (PKCE). Auto return.",
                "PKCE · 授权后自动返回 localhost",
            ),
            lang.pick("fastest · recommended", "最快 · 推荐"),
        ),
        (
            lang.pick("Manual callback", "手动回调"),
            lang.pick(
                "Paste the full nativeclient redirect URL (hidden).",
                "粘贴完整回调网址（不回显）",
            ),
            lang.pick(
                "works on remote/headless-ish terminals",
                "适用于远程/无头环境",
            ),
        ),
    ];
    let card_h = if inner.height >= 12 { 4 } else { 3 };
    let gap_h = if inner.height >= 13 { 1 } else { 0 };
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(card_h),
            Constraint::Length(gap_h),
            Constraint::Length(card_h),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .split(inner);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![Span::styled(
                lang.pick(
                    "i Client ID · personal accounts only",
                    "i 客户端 ID · 仅限个人 Microsoft 账号",
                ),
                Style::default().fg(p.cyan).bg(p.surface),
            )]),
            Line::from(vec![Span::styled(
                lang.pick(
                    "Credentials stay in the OS keychain or approved encrypted store.",
                    "凭据保存在系统钥匙串或已确认的加密存储中。",
                ),
                Style::default().fg(p.text_faint).bg(p.surface),
            )]),
        ])
        .style(Style::default().bg(p.surface)),
        rows[0],
    );
    for (index, option) in options.iter().enumerate() {
        let rect = rows[1 + index * 2];
        let active = index == selected;
        let color = if active { p.cyan } else { p.border };
        let bg = if active {
            theme::mix(p.surface, p.cyan, 0.14)
        } else {
            p.surface
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(color).bg(bg));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let title = Line::from(vec![
            Span::styled(
                if active { "▌ " } else { "  " },
                Style::default().fg(color).bg(bg),
            ),
            Span::styled(
                option.0,
                Style::default()
                    .fg(if active { p.text } else { p.text_dim })
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   {}", option.2),
                Style::default().fg(p.text_faint).bg(bg),
            ),
        ]);
        let description = Line::from(vec![Span::styled(
            format!(
                "  {}",
                theme::truncate_width(option.1, inner.width.saturating_sub(3) as usize)
            ),
            Style::default().fg(p.text_faint).bg(bg),
        )]);
        frame.render_widget(
            Paragraph::new(vec![title, description]).style(Style::default().bg(bg)),
            inner,
        );
        register_mouse(rect, MouseAction::LoginRow(index));
    }
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            lang.pick(
                "↑↓ choose · Enter sign in · i ID · Esc",
                "↑↓ 选择 · 回车登录 · i 配置 ID · Esc 取消",
            ),
            Style::default().fg(p.text_faint).bg(p.surface),
        )]))
        .alignment(Alignment::Center)
        .style(Style::default().bg(p.surface)),
        rows[5],
    );
}
