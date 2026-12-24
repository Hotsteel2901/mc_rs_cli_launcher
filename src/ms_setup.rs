//! Shared terminal copy for the client settings page, CLI and setup wizard.
//! Never include the supplied ID, even when parsing fails.
use crate::{
    auth::client::{self, Client, Source},
    tui::i18n::Lang,
};
use std::path::Path;

pub fn status(client: &Client, lang: Lang) -> &'static str {
    match (client.source, client.valid()) {
        (Source::Missing, _) => {
            lang.pick("Client ID not configured", "尚未设置应用程序（客户端）ID")
        }
        (Source::Environment, false) => {
            lang.pick("Invalid environment override", "环境变量无效，已阻止回退")
        }
        (Source::Environment, true) => lang.pick("Using environment override", "当前使用环境变量"),
        (Source::Saved, false) => {
            lang.pick("Saved ID invalid or unreadable", "已保存的 ID 无效或不可读")
        }
        (Source::Saved, true) => lang.pick(
            "Using ID saved in this game directory",
            "当前使用游戏目录中保存的 ID",
        ),
        (Source::Build, false) => lang.pick("Invalid build setting", "编译时配置无效"),
        (Source::Build, true) => lang.pick("Using ID supplied by this build", "当前使用编译时配置"),
    }
}
pub fn guide(client: &Client, lang: Lang) -> Vec<&'static str> {
    let mut lines = Vec::new();
    if client.source == Source::Environment {
        lines.extend([
            "MC_LAUNCHER_CLIENT_ID",
            if client.valid() {
                lang.pick(
                    "To save locally, unset and restart. Fish:",
                    "如要保存到本地，清除变量后重启。Fish：",
                )
            } else {
                lang.pick(
                    "Fix it or unset it and restart. Fish:",
                    "修正变量，或清除后重启。Fish 命令：",
                )
            },
            "set -e MC_LAUNCHER_CLIENT_ID",
        ]);
        if client.saved {
            lines.push(lang.pick(
                "A saved ID is currently masked.",
                "当前环境变量覆盖了已保存的 ID。",
            ));
        }
    }
    lines.extend([
        lang.pick(
            "Use an approved Application (client) ID.",
            "请使用获准的应用程序（客户端）ID。",
        ),
        lang.pick(
            "Not your email, password or client secret.",
            "不要输入邮箱、密码或客户端密钥。",
        ),
        lang.pick(
            "App owner: Entra → App registrations → New",
            "应用所有者：Entra → 应用注册 → 新注册",
        ),
        client::PORTAL,
        lang.pick(
            "Support personal Microsoft accounts.",
            "受众须支持个人 Microsoft 账号。",
        ),
        lang.pick(
            "Authentication → Allow public client flows",
            "身份验证 → 允许公共客户端流 → 是",
        ),
        lang.pick(
            "Xbox / Minecraft API approval may be needed.",
            "Xbox / Minecraft API 可能另需审批。",
        ),
        lang.pick(
            "Saving checks format only, not ownership.",
            "保存只查格式，不验证审核或游戏权益。",
        ),
        lang.pick(
            "Register this desktop redirect for auto-return:",
            "浏览器自动返回需登记桌面应用回调：",
        ),
        crate::auth::MS_REDIRECT,
        lang.pick(
            "Order: environment > saved here > build.",
            "优先级：运行时环境变量 > 本目录 > 编译值。",
        ),
        lang.pick(
            "Local CLI (use the same --dir):",
            "持久保存（请使用相同的 --dir）：",
        ),
        "hot-rs-launcher microsoft-client CLIENT_UUID",
        lang.pick("Fish override for this shell:", "Fish 临时环境变量："),
        client::FISH,
        lang.pick(
            "Replace CLIENT_UUID with the approved ID.",
            "将 CLIENT_UUID 换成获准的应用 ID。",
        ),
        lang.pick(
            "Offline profiles grant no game entitlement.",
            "离线档案仅供本地使用，不授予正版权益。",
        ),
        "docs/MICROSOFT.md",
    ]);
    lines
}
pub fn print_guide(client: &Client, lang: Lang) {
    println!("  Microsoft · {}", status(client, lang));
    for line in guide(client, lang) {
        println!("  {line}");
    }
}
pub fn configure(
    dir: &Path,
    raw: Option<&str>,
    reset: bool,
    replace: bool,
    json: bool,
    lang: Lang,
) {
    let operation = if reset {
        "reset"
    } else if raw.is_some() {
        "save"
    } else {
        "status"
    };
    let result = if let Some(id) = raw {
        client::save(dir, id, replace)
    } else if reset {
        client::clear(dir)
    } else {
        Ok(())
    };
    let client = Client::load(dir);
    if json {
        println!(
            "{}",
            serde_json::json!({
                "action":operation,"ok":result.is_ok(),"client_id_source":client.source.key(),
                "saved_client":client.saved,"client_id_format_valid":client.valid(),
                "registration_verified":false,"network":false,
                "hint":result.as_ref().err().map(|e|e.to_string()).unwrap_or_else(||client.hint().into())
            })
        );
    } else if let Err(error) = &result {
        eprintln!("{error}");
    } else {
        if reset {
            println!(
                "{}",
                lang.pick(
                    "Local setting cleared. Accounts were not removed.",
                    "已清除本目录设置，账号未删除。"
                )
            );
        } else if raw.is_some() {
            println!(
                "{}",
                lang.pick(
                    "ID saved locally. No sign-in attempted. Sign in again after switching apps.",
                    "已在本目录保存，未发起登录。切换应用后请重新登录。"
                )
            );
        }
        print_guide(&client, lang);
    }
    if result.is_err() {
        std::process::exit(1)
    }
}
/// Saving and authorization are deliberately separate decisions. A blank
/// response or Esc never creates an account or initiates a network request.
pub fn wizard_client(dir: &Path, lang: Lang) -> bool {
    let current = Client::load(dir);
    print_guide(&current, lang);
    if current.source == Source::Environment {
        return false;
    }
    let label = lang.pick(
        "  Client UUID (hidden; Enter skips, Esc cancels): ",
        "  客户端 UUID（不回显，回车跳过，Esc 取消）：",
    );
    loop {
        let id = match crate::auth::read_entry(label, true) {
            Ok(id) if !id.trim().is_empty() => id,
            _ => return false,
        };
        if crate::auth::validate_client(&id).is_err() {
            println!(
                "{}",
                lang.pick(
                    "Invalid UUID. Enter the Application (client) ID, not a secret.",
                    "UUID 格式错误。请填写应用程序（客户端）ID，不要输入密钥。"
                )
            );
            continue;
        }
        if current.saved
            && !crate::prompt_line(
                lang.pick(
                    "Replace the saved ID? Sign in again after switching apps (y/N)",
                    "替换已保存 ID？切换应用后须重新登录 (y/N)",
                ),
                "n",
            )
            .eq_ignore_ascii_case("y")
        {
            return false;
        }
        if let Err(e) = client::save(dir, &id, current.saved) {
            eprintln!("{e}");
            return false;
        }
        println!(
            "{}",
            lang.pick(
                "Client ID saved. Format only; sign-in has not started.",
                "已保存客户端 ID。仅检查格式，尚未登录。"
            )
        );
        return true;
    }
}
