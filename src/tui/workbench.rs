//! Build action and option lists from the executable's actual clap schema.
use super::i18n::{action_zh, Lang};
use super::{app::App, input::TextInput, theme, ui::widgets::input_line};
use crossterm::event::{
    Event, KeyCode as K, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::{
    layout::{Constraint as C, Layout},
    style::{Modifier, Style},
    text::Line,
    widgets::{Block, Paragraph, Wrap},
    Frame,
};
use std::collections::BTreeMap;

struct Item {
    name: String,
    help: String,
    value: bool,
}
fn category(name: &str) -> &'static str {
    if name.contains("login")
        || name.contains("logout")
        || matches!(name, "accounts" | "offline" | "microsoft-client")
    {
        "Accounts  账号"
    } else if name.contains("save") || name.contains("backup") {
        "Worlds  存档备份"
    } else if name.contains("server") || name == "ping" {
        "Servers  服务器"
    } else if name.contains("pack")
        || name.contains("shader")
        || name.contains("mod")
        || name.contains("search")
        || name.starts_with("cf-")
        || matches!(name, "import" | "detail" | "project" | "info")
    {
        "Content  内容模组"
    } else if name.contains("version")
        || name.contains("install")
        || matches!(
            name,
            "download" | "play" | "launch" | "select" | "config" | "options" | "list-loaders"
        )
    {
        "Instances  实例启动"
    } else {
        "Tools  工具维护"
    }
}
#[derive(Default)]
pub struct Desk {
    actions: Vec<Item>,
    fields: Vec<Item>,
    action: String,
    values: BTreeMap<String, String>,
    filter: TextInput,
    edit: Option<TextInput>,
    all_fields: bool,
    choices: Vec<String>,
    suggestions: Vec<String>,
    choice_rows: std::ops::Range<u16>,
    choice_offset: usize,
    suggestion: Option<usize>,
    review: bool,
    sel: usize,
    error: String,
    visible: std::ops::Range<u16>,
    first: usize,
}
pub enum Outcome {
    Stay,
    Close,
    Run(Vec<String>),
}
impl Desk {
    pub fn new(lang: Lang) -> Self {
        let mut desk = Self::default();
        for arg in crate::build_cli().get_arguments() {
            if arg.get_id() == "ACTION" {
                for v in arg.get_possible_values() {
                    let name = v.get_name();
                    if !matches!(name, "ui" | "tui") {
                        desk.actions.push(Item {
                            name: name.into(),
                            help: if lang == Lang::Chinese {
                                format!(
                                    "{}  ·  {}",
                                    action_zh(name).unwrap_or(name),
                                    category(name).split_whitespace().last().unwrap_or_default()
                                )
                            } else {
                                category(name).into()
                            },
                            value: false,
                        });
                    }
                }
            } else if arg.get_long() != Some("dir") {
                let name = arg
                    .get_long()
                    .map(|s| format!("--{s}"))
                    .unwrap_or_else(|| arg.get_id().to_string());
                let mut help = arg.get_help().map(|s| s.to_string()).unwrap_or_default();
                if lang == Lang::Chinese {
                    if let Some(zh) = action_zh(&name) {
                        help = zh.to_owned()
                    }
                }
                let choices = arg.get_possible_values();
                if !choices.is_empty() {
                    help.push_str(&format!(
                        "  [{}]",
                        choices
                            .iter()
                            .map(|v| v.get_name())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    ))
                }
                desk.fields.push(Item {
                    name,
                    help,
                    value: arg.get_action().takes_values(),
                });
            }
        }
        desk.actions
            .sort_by(|a, b| (&a.help, &a.name).cmp(&(&b.help, &b.name)));
        desk.fields.sort_by_key(|a| match a.name.as_str() {
            "QUERY" => 0,
            "--version" => 1,
            "--loader" => 2,
            "--dry-run" => 3,
            "--json" => 4,
            "EXTRA" => 6,
            _ => 5,
        });
        desk
    }
    fn prioritize(&mut self) {
        let preferred = crate::completion::preferred(&self.action);
        self.fields.sort_by_key(|f| {
            preferred
                .iter()
                .position(|&name| name == f.name)
                .unwrap_or(preferred.len())
        });
    }
    fn rows(&self) -> Vec<&Item> {
        let list = if self.action.is_empty() {
            &self.actions
        } else {
            &self.fields
        };
        let q = self.filter.value().to_lowercase();
        let preferred = crate::completion::preferred(&self.action);
        let mut rows: Vec<_> = list
            .iter()
            .filter(|i| {
                if self.review {
                    self.values.contains_key(&i.name)
                } else if !self.action.is_empty() && !self.all_fields && q.is_empty() {
                    preferred.contains(&i.name.as_str()) || self.values.contains_key(&i.name)
                } else {
                    i.name.to_lowercase().contains(&q) || i.help.to_lowercase().contains(&q)
                }
            })
            .collect();
        if !q.is_empty() {
            rows.sort_by_key(|f| {
                let name = f.name.trim_start_matches('-');
                let q = q.trim_start_matches('-');
                (name != q, !name.starts_with(q), !name.contains(q))
            });
        }
        rows
    }
    fn args(&self) -> Result<Vec<String>, String> {
        let mut args = vec![self.action.clone()];
        for (key, value) in self
            .values
            .iter()
            .filter(|(k, _)| k.starts_with("--"))
            .chain(
                ["QUERY", "EXTRA"]
                    .iter()
                    .filter_map(|k| self.values.get_key_value(*k)),
            )
        {
            if matches!(key.as_str(), "QUERY" | "EXTRA") && !args.iter().any(|s| s == "--") {
                args.push("--".into())
            }
            match key.as_str() {
                "QUERY" => args.push(value.clone()),
                "EXTRA" => args
                    .extend(crate::split_args(value).map_err(|_| "Unclosed quote / 引号未闭合")?),
                _ if value.is_empty() => args.push(key.clone()),
                _ => args.push(format!("{key}={value}")),
            }
        }
        // Validate without exposing user input in an error or activity log.
        if let Err(e) = crate::build_cli()
            .no_binary_name(true)
            .try_get_matches_from(&args)
        {
            if !matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayVersion | clap::error::ErrorKind::DisplayHelp
            ) {
                return Err(format!("Invalid options / 参数错误 · {:?}", e.kind()));
            }
        }
        Ok(args)
    }
    pub fn command(
        exe: std::path::PathBuf,
        dir: &std::path::Path,
        args: &[String],
    ) -> std::process::Command {
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--dir").arg(dir);
        let mut positional = false;
        for arg in args {
            positional |= arg == "--";
            if !positional {
                if let Some(key) = arg.strip_prefix("--cf-api-key=") {
                    cmd.env("MC_LAUNCHER_CF_API_KEY", key);
                    continue;
                }
                if let Some(proxy) = arg.strip_prefix("--proxy=") {
                    cmd.env("HTTPS_PROXY", proxy);
                    continue;
                }
            }
            cmd.arg(arg);
        }
        cmd
    }
    pub fn failed(&mut self, lang: Lang, reason: &str) {
        self.review = false;
        self.reset();
        self.error = format!(
            "{} · {reason}",
            lang.pick(
                "Command failed. Edit the retained fields and review again",
                "执行失败，参数已保留，可修改后重新预览"
            )
        );
    }
    fn reset(&mut self) {
        self.filter.clear();
        self.sel = 0;
        self.error.clear()
    }
    fn suggest(&mut self, app: &App, key: &str, prefix: &str) {
        self.suggestion = None;
        self.suggestions = crate::completion::values(
            &self.action,
            key,
            &app.game_dir,
            self.values
                .get("--version")
                .map(String::as_str)
                .or(app.settings.active_version.as_deref()),
            prefix,
        );
    }
    // Filter a field snapshot while typing. Only explicit completion requests
    // re-read the filesystem when the snapshot has no matching entry.
    fn filter_choices(&mut self) {
        self.suggestion = None;
        self.suggestions.clear();
        if let Some(edit) = &self.edit {
            self.suggestions.extend(
                self.choices
                    .iter()
                    .filter(|s| s.starts_with(edit.value()))
                    .cloned(),
            );
        }
    }
    pub fn input(&mut self, event: Event, app: &App) -> Outcome {
        let (key, ctrl) = match event {
            Event::Key(k)
                if k.kind != KeyEventKind::Release
                    && (k.code != K::F(10) || k.kind == KeyEventKind::Press) =>
            {
                (k.code, k.modifiers.contains(KeyModifiers::CONTROL))
            }
            Event::Mouse(m) => match m.kind {
                MouseEventKind::ScrollUp => (K::Up, false),
                MouseEventKind::ScrollDown => (K::Down, false),
                MouseEventKind::Down(MouseButton::Left)
                    if self.edit.is_some() && self.choice_rows.contains(&m.row) =>
                {
                    let index = self.choice_offset + usize::from(m.row - self.choice_rows.start);
                    if let (Some(edit), Some(value)) = (&mut self.edit, self.suggestions.get(index))
                    {
                        edit.set(value.clone());
                        self.suggestion = Some(index);
                    }
                    return Outcome::Stay;
                }
                MouseEventKind::Down(MouseButton::Left)
                    if self.edit.is_none() && self.visible.contains(&m.row) =>
                {
                    self.sel = self.first + usize::from(m.row - self.visible.start);
                    (K::Enter, false)
                }
                _ => return Outcome::Stay,
            },
            Event::Paste(s) if !self.review => {
                if let Some(edit) = &mut self.edit {
                    edit.insert_str(&s);
                    self.filter_choices();
                } else {
                    self.filter.insert_str(&s);
                    self.sel = 0
                }
                return Outcome::Stay;
            }
            _ => return Outcome::Stay,
        };
        self.error.clear();
        let rows = self.rows();
        let last = rows.len().saturating_sub(1);
        let current = rows.get(self.sel).map(|i| (i.name.clone(), i.value));
        if self.edit.is_some() && matches!(key, K::Tab | K::BackTab | K::Down | K::Up) {
            if let Some((name, _)) = current {
                if self.suggestions.is_empty() {
                    let prefix = self.edit.as_ref().unwrap().value().to_owned();
                    self.suggest(app, &name, &prefix);
                }
                let n = self.suggestions.len();
                if n == 0 {
                    self.error = app
                        .lang()
                        .pick("No local matches", "没有匹配的本地候选")
                        .into()
                } else {
                    let reverse = matches!(key, K::Up | K::BackTab);
                    let next = match (self.suggestion, reverse) {
                        (Some(i), true) => (i + n - 1) % n,
                        (Some(i), false) => (i + 1) % n,
                        (None, true) => n - 1,
                        (None, false) => 0,
                    };
                    self.suggestion = Some(next);
                    self.edit
                        .as_mut()
                        .unwrap()
                        .set(self.suggestions[next].clone());
                }
            }
            return Outcome::Stay;
        }
        if let Some(edit) = &mut self.edit {
            match key {
                K::Esc => self.edit = None,
                K::Enter => {
                    if let Some((name, _)) = current {
                        if edit.value().is_empty() {
                            self.values.remove(&name);
                        } else {
                            self.values.insert(name, edit.value().into());
                        }
                    }
                    self.edit = None;
                    if !self.filter.value().is_empty() {
                        self.reset()
                    }
                }
                K::Left => edit.left(),
                K::Right => edit.right(),
                K::Home => edit.home(),
                K::End => edit.end(),
                K::Backspace => edit.backspace(),
                K::Delete => edit.delete(),
                K::Char('u') if ctrl => edit.clear(),
                K::Char(c) if !ctrl => edit.insert_char(c),
                _ => (),
            }
            if self.edit.is_none() {
                self.choices.clear();
                self.choice_rows = 0..0;
            }
            if matches!(
                key,
                K::Backspace | K::Delete | K::Char(_) | K::Enter | K::Esc
            ) {
                self.filter_choices();
            }
            return Outcome::Stay;
        }
        // Pin the displayed target before review so a simultaneous CLI switch
        // cannot redirect a confirmed operation to a different instance.
        if key == K::F(10)
            && !self.review
            && crate::selection::uses_active(&self.action, self.values.contains_key("QUERY"))
        {
            if let Some(v) = app.current_version() {
                self.values
                    .entry("--version".into())
                    .or_insert_with(|| v.id.clone());
            }
        }
        match key {
            K::Esc if self.review => {
                self.review = false;
                self.reset()
            }
            K::Esc if !self.filter.value().is_empty() => self.reset(),
            K::Esc if !self.action.is_empty() => {
                self.action.clear();
                self.values.clear();
                self.reset()
            }
            K::Esc | K::F(2) => return Outcome::Close,
            K::Up => self.sel = self.sel.saturating_sub(1),
            K::Down => self.sel = (self.sel + 1).min(last),
            K::PageUp => self.sel = self.sel.saturating_sub(8),
            K::PageDown => self.sel = (self.sel + 8).min(last),
            K::Home => self.sel = 0,
            K::End => self.sel = last,
            K::F(10) if !self.action.is_empty() => match self.args() {
                Ok(args) if self.review => return Outcome::Run(args),
                Ok(_) => {
                    self.review = true;
                    self.reset()
                }
                Err(e) => self.error = e,
            },
            _ if self.review => (),
            K::F(3) if !self.action.is_empty() => {
                self.all_fields = !self.all_fields;
                self.reset()
            }
            K::F(4) if !self.action.is_empty() => {
                if let Some(v) = app.current_version() {
                    self.values.insert("--version".into(), v.id.clone());
                } else {
                    self.error = app.lang().pick("No active instance", "没有当前实例").into();
                }
            }
            K::Delete => {
                if let Some((name, _)) = current {
                    self.values.remove(&name);
                }
            }
            K::Enter => {
                if let Some((name, takes_value)) = current {
                    if self.action.is_empty() {
                        self.action = name;
                        self.all_fields = false;
                        self.prioritize();
                        self.reset()
                    } else if takes_value {
                        let mut edit = TextInput::default().with_max_chars(8192);
                        edit.set(self.values.get(&name).cloned().unwrap_or_default());
                        self.suggest(app, &name, "");
                        self.choices.clone_from(&self.suggestions);
                        self.edit = Some(edit)
                    } else if self.values.remove(&name).is_none() {
                        self.values.insert(name, String::new());
                    }
                }
            }
            K::Backspace => {
                self.filter.backspace();
                self.sel = 0
            }
            K::Char(c) if !ctrl => {
                self.filter.insert_char(c);
                self.sel = 0
            }
            _ => (),
        }
        Outcome::Stay
    }
    pub fn draw(&mut self, frame: &mut Frame, app: &App) {
        let p = theme::palette();
        let l = app.lang();
        let base = Style::default().bg(p.bg).fg(p.text);
        let bold = base.add_modifier(Modifier::BOLD);
        let area = frame.area();
        frame.render_widget(Block::default().style(base), area);
        let [title, query, list, detail, keys] = Layout::vertical([
            C::Length(2),
            C::Length(2),
            C::Min(3),
            C::Length(4),
            C::Length(2),
        ])
        .areas(area);
        let h = list.height as usize;
        let count = self.rows().len();
        self.sel = self.sel.min(count.saturating_sub(1));
        self.first = self.sel.saturating_sub(h / 2).min(count.saturating_sub(h));
        self.visible = list.y..list.y + h.min(count) as u16;
        let rows = self.rows();
        let browse = self.action.is_empty();
        let current = rows.get(self.sel);
        let field_name = current.map(|item| item.name.clone()).unwrap_or_default();
        let stage = if self.edit.is_some() {
            l.pick("02  VALUE", "02  参数值")
        } else if browse {
            l.pick("01  ACTIONS", "01  全部操作")
        } else if self.review {
            l.pick("03  REVIEW", "03  确认执行")
        } else if self.all_fields || !self.filter.value().is_empty() {
            l.pick("02  OPTIONS", "02  全部参数")
        } else {
            l.pick("02  COMMON", "02  常用参数")
        };
        let counter = if self.edit.is_some() {
            match self.suggestion {
                Some(idx) => format!("{}   {}/{}", field_name, idx + 1, self.suggestions.len()),
                None => field_name.clone(),
            }
        } else {
            format!("{}/{}", (self.sel + 1).min(rows.len()), rows.len())
        };
        let second = if !browse && !self.review && self.edit.is_none() {
            let summary = self
                .fields
                .iter()
                .filter(|item| self.values.contains_key(&item.name))
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>();
            if summary.is_empty() {
                l.pick("  CLI defaults", "  使用 CLI 默认值").to_owned()
            } else {
                format!(
                    "  {} {}   {}",
                    l.pick("Set", "已设置"),
                    summary.len(),
                    summary.join("  ")
                )
            }
        } else {
            String::new()
        };
        let heading = if area.width < 74 {
            format!(" {stage}  {}  {counter}", self.action)
        } else {
            format!("  HOT / RS    {stage}    {}    {counter}", self.action)
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(heading),
                Line::styled(second, base.fg(p.text_dim).bg(p.surface)),
            ])
            .style(bold.fg(p.green).bg(p.surface)),
            title,
        );
        let secret = |key: &str| matches!(key, "--cf-api-key" | "--proxy");
        let line = if self.review {
            Line::from(format!("  --dir {}", app.game_dir.display()))
        } else {
            let field = self.edit.as_ref().unwrap_or(&self.filter);
            let masked;
            let field = if self.edit.is_some() && current.is_some_and(|i| secret(&i.name)) {
                masked = field.masked();
                &masked
            } else {
                field
            };
            input_line(
                field,
                query.width,
                true,
                0.,
                p.surface_hi,
                if self.edit.is_some() {
                    l.pick("Value", "输入值")
                } else {
                    l.pick("Type to filter…", "输入关键词筛选…")
                },
            )
        };
        frame.render_widget(Paragraph::new(line).style(base.fg(p.cyan)), query);
        if let Some((item, _)) = current.zip(self.edit.as_ref()) {
            let description = item.help.clone();
            let selected = self.suggestion;
            let offset = selected
                .unwrap_or(0)
                .saturating_sub(h / 2)
                .min(self.suggestions.len().saturating_sub(h));
            self.choice_rows = list.y..list.y + h.min(self.suggestions.len()) as u16;
            self.choice_offset = offset;
            let lines = self
                .suggestions
                .iter()
                .enumerate()
                .skip(offset)
                .take(h)
                .map(|(index, value)| {
                    if selected == Some(index) {
                        Line::styled(format!("  › {value}"), bold.bg(p.cyan).fg(p.bg))
                    } else {
                        Line::styled(format!("    {value}"), base)
                    }
                })
                .collect::<Vec<_>>();
            let body = if lines.is_empty() {
                Paragraph::new(l.pick(
                    "  Type a value · Tab to complete",
                    "  直接输入值，按 Tab 尝试补全",
                ))
                .style(base.fg(p.text_dim))
            } else {
                Paragraph::new(lines)
            };
            frame.render_widget(body, list);
            let help = if self.error.is_empty() {
                format!(
                    "  {}  ·  {}\n  {}",
                    field_name,
                    self.suggestions.len(),
                    description
                )
            } else {
                self.error.clone()
            };
            frame.render_widget(
                Paragraph::new(help)
                    .wrap(Wrap { trim: false })
                    .style(base.bg(p.surface).fg(p.gold)),
                detail,
            );
            let hint = l.pick(
                "Tab / ↑↓ select   Enter save   Ctrl+U clear   Esc discard",
                "Tab / ↑↓ 选值   Enter 保存   Ctrl+U 清空   Esc 放弃",
            );
            frame.render_widget(
                Paragraph::new(hint)
                    .style(bold.fg(p.cyan))
                    .wrap(Wrap { trim: false }),
                keys,
            );
            return;
        }
        let start = self.first;
        let lines = rows
            .iter()
            .enumerate()
            .skip(start)
            .take(h)
            .map(|(idx, i)| {
                let value = self.values.get(&i.name);
                let mark = if browse {
                    "›"
                } else if value.is_some() {
                    "✓"
                } else if i.value {
                    "·"
                } else {
                    "□"
                };
                let desc = match value {
                    Some(_) if secret(&i.name) => "••••",
                    Some(v) if !v.is_empty() => v,
                    _ => &i.help,
                };
                Line::styled(
                    format!(" {mark}  {:24}  {desc}", i.name),
                    if idx == self.sel {
                        bold.bg(p.cyan).fg(p.bg)
                    } else if value.is_some() {
                        base.fg(p.green)
                    } else {
                        base
                    },
                )
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines), list);
        let help = if !self.error.is_empty() {
            self.error.clone()
        } else if self.review && rows.is_empty() {
            l.pick("Use CLI defaults", "使用 CLI 默认参数").into()
        } else if let Some(i) = current {
            if browse {
                format!("  {}  /  {}\n  {}", i.help, i.name, app.game_dir.display())
            } else if self.review && !secret(&i.name) {
                format!("  {}  {}", i.name, self.values[&i.name])
            } else {
                format!("  {}  ·  {}", i.name, i.help)
            }
        } else {
            l.pick("No matches", "没有匹配项").into()
        };
        frame.render_widget(
            Paragraph::new(help)
                .wrap(Wrap { trim: false })
                .style(base.bg(p.surface).fg(p.gold)),
            detail,
        );
        let hint = if self.review {
            l.pick(
                "F10 run in terminal   Esc edit",
                "F10 在终端执行   Esc 返回编辑",
            )
        } else if browse {
            l.pick(
                "↑↓ select   Enter options   Esc back",
                "↑↓ 选择   Enter 配置   Esc 返回",
            )
        } else {
            l.pick(
                "Enter edit   Del unset   F3 all/common   F4 version   F10 review   Esc back",
                "Enter 编辑   Del 移除   F3 全部/常用   F4 当前版本   F10 预览   Esc 返回",
            )
        };
        frame.render_widget(
            Paragraph::new(hint)
                .style(bold.fg(p.cyan))
                .wrap(Wrap { trim: false }),
            keys,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_non_ui_action_is_available_and_can_be_parsed() {
        let mut desk = Desk::new(Lang::Chinese);
        for item in desk.actions.iter().chain(&desk.fields) {
            assert!(action_zh(&item.name).is_some(), "{}", item.name);
        }
        let cli = crate::build_cli();
        let possible = cli
            .get_arguments()
            .find(|arg| arg.get_id() == "ACTION")
            .unwrap()
            .get_possible_values();
        assert_eq!(desk.actions.len() + 2, possible.len());
        for action in &desk.actions {
            assert!(!matches!(action.name.as_str(), "tui" | "ui"));
            desk.action.clone_from(&action.name);
            assert_eq!(desk.args().unwrap(), [action.name.as_str()]);
        }
    }
    #[test]
    fn positional_values_cannot_enable_flags_and_secrets_stay_off_argv() {
        let mut d = Desk::new(Lang::Chinese);
        d.action = "import".into();
        d.values.insert("QUERY".into(), "--yes".into());
        d.values
            .insert("EXTRA".into(), "'two paths' --reset".into());
        d.values.insert("--cf-api-key".into(), "example-key".into());
        let args = d.args().unwrap();
        let cmd = Desk::command("launcher".into(), std::path::Path::new("game"), &args);
        assert!(!cmd
            .get_args()
            .any(|arg| arg.to_string_lossy().contains("example-key")));
        let parsed = crate::build_cli()
            .no_binary_name(true)
            .try_get_matches_from(cmd.get_args())
            .unwrap();
        assert!(!parsed.get_flag("yes") && !parsed.get_flag("reset"));
        assert_eq!(parsed.get_one::<String>("QUERY").unwrap(), "--yes");
        assert_eq!(
            parsed
                .get_many::<String>("EXTRA")
                .unwrap()
                .collect::<Vec<_>>(),
            ["two paths", "--reset"]
        );
    }
    #[test]
    fn incompatible_loaders_and_bad_values_do_not_reach_review() {
        let mut d = Desk::new(Lang::Chinese);
        d.action = "play".into();
        d.values.insert("--threads".into(), "0".into());
        assert!(d.args().is_err());
        d.values.clear();
        d.values.insert("--forge".into(), String::new());
        d.values.insert("--fabric".into(), String::new());
        assert!(d.args().is_err());
    }
}
