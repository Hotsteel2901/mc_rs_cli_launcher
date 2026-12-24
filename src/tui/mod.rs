//! A terminal-native frontend for Hot-RS-Launcher.
//!
//! The CLI remains the source of truth: the TUI is an additional action in the
//! same binary, and every long-running operation reuses the CLI/download core.
//! The alternate screen, raw mode and cursor are always restored on quit,
//! suspend, error and main-thread panic.

pub mod app;
pub mod config;
pub(crate) mod i18n;
mod input;
mod jobs;
pub mod theme;
mod ui;
mod workbench;

use std::io::{self, IsTerminal, Write};
use std::panic;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyEventKind};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::terminal::{Clear, ClearType, SetTitle};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

use crate::launcher::MinecraftLauncher;
use crate::progress;
use crate::tui::app::{App, AppCommand, Bootstrap};
use crate::tui::jobs::BackendEvent;

static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);

struct TerminalSession {
    terminal: Terminal<CrosstermBackend<io::Stdout>>,
    active: bool,
}

impl TerminalSession {
    fn enter() -> Result<Self, String> {
        enable_raw_mode().map_err(|e| format!("Cannot enable raw mode: {e}"))?;
        let mut stdout = io::stdout();
        if let Err(error) = execute!(
            stdout,
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableMouseCapture,
            Hide,
            SetTitle("Hot-RS-Launcher"),
            Clear(ClearType::All)
        ) {
            let _ = disable_raw_mode();
            let _ = execute!(
                stdout,
                Show,
                DisableBracketedPaste,
                DisableMouseCapture,
                LeaveAlternateScreen,
                SetTitle("")
            );
            return Err(format!("Cannot enter alternate screen: {error}"));
        }
        let backend = CrosstermBackend::new(io::stdout());
        TERMINAL_ACTIVE.store(true, Ordering::SeqCst);
        let mut terminal = match Terminal::new(backend) {
            Ok(terminal) => terminal,
            Err(error) => {
                restore_terminal_best_effort();
                return Err(format!("Cannot initialize terminal: {error}"));
            }
        };
        if let Err(error) = terminal.clear() {
            restore_terminal_best_effort();
            return Err(format!("Cannot clear terminal: {error}"));
        }
        Ok(Self {
            terminal,
            active: true,
        })
    }

    fn suspend(&mut self) -> Result<(), String> {
        if !self.active {
            return Ok(());
        }
        let mut stdout = io::stdout();
        disable_raw_mode().map_err(|e| e.to_string())?;
        execute!(
            stdout,
            Show,
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen,
            SetTitle("Hot-RS-Launcher")
        )
        .map_err(|e| e.to_string())?;
        let _ = stdout.flush();
        self.active = false;
        TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn resume(&mut self) -> Result<(), String> {
        if self.active {
            return Ok(());
        }
        enable_raw_mode().map_err(|e| e.to_string())?;
        let mut stdout = io::stdout();
        // Only publish the "active" state after the terminal really switched,
        // otherwise a failed resume leaves raw mode enabled while cleanup
        // believes there is nothing to restore.
        if let Err(error) = execute!(
            stdout,
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableMouseCapture,
            Hide,
            Clear(ClearType::All)
        ) {
            let _ = execute!(
                stdout,
                Show,
                DisableBracketedPaste,
                DisableMouseCapture,
                LeaveAlternateScreen
            );
            let _ = disable_raw_mode();
            return Err(error.to_string());
        }
        if let Err(error) = self.terminal.clear() {
            let _ = execute!(
                stdout,
                Show,
                DisableBracketedPaste,
                DisableMouseCapture,
                LeaveAlternateScreen
            );
            let _ = disable_raw_mode();
            return Err(format!("Cannot redraw terminal: {error}"));
        }
        self.active = true;
        TERMINAL_ACTIVE.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn restore(&mut self) {
        if !self.active {
            let _ = disable_raw_mode();
            return;
        }
        let mut stdout = io::stdout();
        let _ = disable_raw_mode();
        let _ = execute!(
            stdout,
            Show,
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen,
            SetTitle("")
        );
        let _ = stdout.flush();
        self.active = false;
        TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.restore();
    }
}

fn restore_panic_hook(hook: &std::sync::Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync>) {
    let hook = hook.clone();
    panic::set_hook(Box::new(move |info| (*hook)(info)));
}

fn restore_terminal_best_effort() {
    if !TERMINAL_ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut stdout = io::stdout();
    let _ = disable_raw_mode();
    let _ = execute!(
        stdout,
        Show,
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen,
        SetTitle("")
    );
    let _ = stdout.flush();
}

/// Run the full-screen frontend until the user quits.
pub fn run(launcher: MinecraftLauncher, bootstrap: Bootstrap) -> Result<(), String> {
    if !terminal_available() {
        return Err(
            "The TUI needs an interactive terminal with ANSI color support. \
             Use the regular CLI commands instead."
                .into(),
        );
    }

    let (tx, rx) = jobs::channel();
    let sink_tx = tx.clone();
    install_progress_sink(sink_tx);
    install_batch_sink(tx.clone());
    install_notice_sink(tx.clone());

    let main_thread = std::thread::current().id();
    // Keep the previous hook alive so leaving the TUI restores the process's
    // original panic behaviour instead of silently replacing it with the
    // default one.
    let previous_hook: std::sync::Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync> =
        std::sync::Arc::from(panic::take_hook());
    let hook = previous_hook.clone();
    panic::set_hook(Box::new(move |info| {
        let on_main = std::thread::current().id() == main_thread;
        if on_main {
            restore_terminal_best_effort();
        }
        // While the alternate screen is active, a background thread panic
        // must not print over the UI. The job runner already turns caught
        // panics into visible error events.
        if on_main || !TERMINAL_ACTIVE.load(Ordering::SeqCst) {
            (*hook)(info);
        }
    }));

    crate::log::set_quiet(true);
    let mut session = match TerminalSession::enter() {
        Ok(session) => session,
        Err(error) => {
            crate::log::set_quiet(false);
            progress::clear_sink();
            progress::clear_batch_sink();
            progress::clear_notice_sink();
            progress::reset_cancel();
            restore_panic_hook(&previous_hook);
            return Err(error);
        }
    };
    let mut app = App::new(launcher, tx.clone(), bootstrap);
    let run_result = event_loop(&mut session, &mut app, &rx, &tx);
    if run_result.is_err() {
        // Error paths may bypass the normal quit cleanup in `event_loop`.
        progress::request_cancel();
        progress::set_job(0);
        jobs::kill_active_child();
        std::thread::sleep(Duration::from_millis(180));
    }
    session.restore();
    crate::log::set_quiet(false);
    progress::clear_sink();
    progress::clear_batch_sink();
    progress::clear_notice_sink();
    progress::reset_cancel();
    restore_panic_hook(&previous_hook);

    match run_result {
        Ok(()) => {
            println!();
            println!(
                "  {}",
                app.lang().pick(
                    "Hot-RS-Launcher TUI closed · CLI is still available with --help",
                    "Hot-RS-Launcher TUI 已关闭 · 仍可使用 CLI（--help）"
                )
            );
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn install_progress_sink(tx: jobs::EventSender) {
    progress::set_sink(Box::new(move |transfer| {
        let job_id = progress::current_job();
        if job_id != 0 {
            let _ = tx.send(BackendEvent::Transfer {
                id: job_id,
                transfer,
            });
        }
    }));
}

fn install_batch_sink(tx: jobs::EventSender) {
    progress::set_batch_sink(Box::new(move |batch| {
        let job_id = progress::current_job();
        if job_id != 0 {
            let _ = tx.send(BackendEvent::Batch { id: job_id, batch });
        }
    }));
}

/// Backend warnings become activity-log lines instead of raw prints that would
/// overwrite the alternate screen.
fn install_notice_sink(tx: jobs::EventSender) {
    progress::set_notice_sink(Box::new(move |level, text| {
        let level = match level {
            progress::NoticeLevel::Warn => jobs::LogLevel::Warn,
            progress::NoticeLevel::Error => jobs::LogLevel::Error,
        };
        let _ = tx.send(BackendEvent::Log { id: 0, level, text });
    }));
}

fn event_loop(
    session: &mut TerminalSession,
    app: &mut App,
    rx: &std::sync::mpsc::Receiver<BackendEvent>,
    tx: &jobs::EventSender,
) -> Result<(), String> {
    let mut desk: Option<workbench::Desk> = None;
    let mut suspended: Option<app::SuspendTask> = None;
    let mut dirty = true;
    let mut last_draw = Instant::now();
    let mut compact = false;
    let mut typing = false;
    let colors = theme::TerminalColors::detect();
    loop {
        app.tick();
        for _ in 0..256 {
            match rx.try_recv() {
                Ok(event) => {
                    app.handle_backend(event);
                    dirty = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }
        if app.should_quit() {
            break;
        }

        // A redraw writes cursor/reset sequences even when the diff is empty.
        // Wake immediately on user input; only sample the clock at 1 Hz while idle.
        let animated = desk.is_none() && (app.wants_fast_frames() || !app.particles.is_empty());
        // Coalesce already queued text input, never wait for the next keystroke.
        let burst = typing
            && last_draw.elapsed() < Duration::from_millis(16)
            && event::poll(Duration::ZERO).map_err(|e| e.to_string())?;
        typing = false;
        if !burst && (dirty || animated || last_draw.elapsed() >= Duration::from_secs(1)) {
            session
                .terminal
                .draw(|frame| {
                    let rect = frame.area();
                    compact = rect.width < 52 || rect.height < 16;
                    if let Some(d) = desk.as_mut().filter(|_| !compact) {
                        d.draw(frame, app)
                    } else {
                        ui::render(frame, app);
                    }
                    colors.apply(frame.buffer_mut());
                })
                .map_err(|e| format!("Cannot draw TUI: {e}"))?;
            dirty = false;
            last_draw = Instant::now();
        }
        let frame_wait = if animated {
            Duration::from_millis(if app.settings.reduced_motion { 95 } else { 33 })
        } else {
            Duration::from_millis(150)
                .min(Duration::from_secs(1).saturating_sub(last_draw.elapsed()))
        };
        if event::poll(frame_wait).map_err(|e| format!("Input error: {e}"))? {
            let input = event::read().map_err(|e| format!("Input error: {e}"))?;
            typing = matches!(input,Event::Key(k) if matches!(k.code,event::KeyCode::Char(_)|event::KeyCode::Backspace));
            if matches!(input,Event::Mouse(mouse) if mouse.kind==event::MouseEventKind::Moved) {
                continue;
            }
            dirty = true;
            if compact {
                // Never dispatch destructive shortcuts, pasted paths, or a hidden dialog.
                if let Event::Key(key) = input {
                    if key.kind != KeyEventKind::Release {
                        match key.code {
                            event::KeyCode::Char('q')
                                if !app.job.as_ref().is_some_and(|j| j.is_running()) =>
                            {
                                app.request_quit()
                            }
                            event::KeyCode::Char('c') => app.cancel_job(),
                            _ => {}
                        }
                    }
                }
                continue;
            }
            if let Some(d) = desk.as_mut() {
                match d.input(input, app) {
                    workbench::Outcome::Stay => (),
                    workbench::Outcome::Close => desk = None,
                    workbench::Outcome::Run(args) => {
                        session.suspend()?;
                        let status = std::env::current_exe().and_then(|exe| {
                            workbench::Desk::command(exe, &app.game_dir, &args).status()
                        });
                        let ok = status.as_ref().is_ok_and(|s| s.success());
                        if ok {
                            desk = None;
                        }
                        let message = match status {
                            Ok(s) => s.to_string(),
                            Err(e) => e.to_string(),
                        };
                        println!(
                            "\n  {} · {} · {}",
                            args[0],
                            message,
                            app.lang().pick("Enter to return", "回车返回")
                        );
                        let _ = io::stdin().read_line(&mut String::new());
                        session.resume()?;
                        if ok
                            && matches!(
                                args[0].as_str(),
                                "select" | "rename-version" | "remove-version" | "delete-version"
                            )
                        {
                            if let Ok(id) = crate::selection::saved(&app.game_dir) {
                                if id != app.settings.active_version {
                                    app.settings.active_version = id;
                                    app.settings.active_loader = None;
                                    app.versions_filter.clear();
                                }
                            }
                        }
                        app.refresh_local();
                        if ok && args[0] == "select" {
                            if let Some(index) = app
                                .versions
                                .iter()
                                .position(|v| Some(&v.id) == app.settings.active_version.as_ref())
                            {
                                app.version_sel = index;
                                app.version_state.select(Some(index));
                            }
                        }
                        let level = if ok {
                            jobs::LogLevel::Ok
                        } else {
                            jobs::LogLevel::Error
                        };
                        app.add_log(level, format!("{} · {}", args[0], message));
                        if let Some(d) = &mut desk {
                            d.failed(app.lang(), &message);
                        } else {
                            app.toast(
                                level,
                                format!("{} · {}", args[0], app.lang().pick("Completed", "已完成")),
                            );
                        }
                    }
                }
                continue;
            }
            let open_desk = matches!(input,Event::Key(k) if k.code==event::KeyCode::F(2)&&k.kind==KeyEventKind::Press)
                || matches!(input,Event::Mouse(m) if m.kind==event::MouseEventKind::Down(event::MouseButton::Left)&&m.row==1&&m.column<14);
            if open_desk
                && !app.inline_filter_active()
                && app.modal.is_none()
                && !app.search.open
                && !app.splash_active()
            {
                if app.job.as_ref().is_some_and(|j| j.is_running()) {
                    app.toast(
                        jobs::LogLevel::Warn,
                        app.lang()
                            .pick("Wait for the current task", "请等待当前任务完成"),
                    );
                } else {
                    desk = Some(workbench::Desk::new(app.lang()))
                }
                continue;
            }
            match input {
                Event::Key(key) => {
                    if key.kind != KeyEventKind::Release {
                        if let AppCommand::Suspend(task) = app.handle_key(key) {
                            suspended = Some(task);
                        }
                    }
                }
                Event::Paste(text) => app.handle_paste(&text),
                Event::Mouse(mouse) => {
                    let hit = ui::mouse_action_at(mouse.column, mouse.row);
                    if let AppCommand::Suspend(task) = app.handle_mouse(mouse, hit) {
                        suspended = Some(task);
                    }
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }

        if let Some(task) = suspended.take() {
            progress::clear_sink();
            progress::clear_batch_sink();
            session.suspend()?;
            crate::log::set_quiet(false);
            let result = app.perform_suspended(task);
            crate::log::set_quiet(true);
            session.resume()?;
            install_progress_sink(tx.clone());
            install_batch_sink(tx.clone());
            app.after_suspended(task, result);
            app.tick();
        }
    }
    // Let cancellation reach an in-flight worker before the process exits so
    // temporary download files are dropped and child process trees are gone.
    let wait_for_job = app.job.as_ref().is_some_and(|job| job.is_running());
    progress::request_cancel();
    progress::set_job(0);
    jobs::kill_active_child();
    if wait_for_job {
        let deadline = Instant::now() + Duration::from_millis(1200);
        while Instant::now() < deadline {
            match rx.try_recv() {
                Ok(BackendEvent::Finished { id, .. })
                    if app.job.as_ref().is_some_and(|job| job.id == id) =>
                {
                    break;
                }
                Ok(_) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }
    }
    std::thread::sleep(Duration::from_millis(60));
    Ok(())
}

/// True when the process appears to own an interactive terminal.
pub fn terminal_available() -> bool {
    let is_tty = io::stdout().is_terminal() && io::stdin().is_terminal();
    if !is_tty {
        return false;
    }
    // `TERM=dumb` advertises no cursor-addressing or color support; drawing the
    // UI there would only spray escape codes across the screen.
    if !cfg!(windows) && std::env::var("TERM").is_ok_and(|value| value.eq_ignore_ascii_case("dumb"))
    {
        return false;
    }
    true
}
