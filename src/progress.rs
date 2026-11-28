//! Optional, transport-neutral download progress reporting.
//!
//! The CLI renders progress with `indicatif`.  The TUI installs sinks here so
//! the same download code can feed the animated frontend without printing over
//! the alternate screen.  Child processes opt in through
//! `MC_LAUNCHER_TUI_PROGRESS` and emit one JSON object per line on stderr.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A single transfer update. `id` is stable for the lifetime of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferEvent {
    pub id: String,
    pub label: String,
    pub bytes: u64,
    pub total: Option<u64>,
    pub done: bool,
}

/// Aggregated progress for a multi-file batch download (libraries, assets,
/// modpack files, Java runtime).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchEvent {
    pub label: String,
    pub done_files: usize,
    pub total_files: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub active_workers: usize,
    pub source: String,
    pub chunked: bool,
    pub retries: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeLevel {
    Warn,
    Error,
}

type Sink = Arc<dyn Fn(TransferEvent) + Send + Sync + 'static>;
type BatchSink = Arc<dyn Fn(BatchEvent) + Send + Sync + 'static>;
type NoticeSink = Arc<dyn Fn(NoticeLevel, String) + Send + Sync + 'static>;

static SINK: Mutex<Option<Sink>> = Mutex::new(None);
static BATCH_SINK: Mutex<Option<BatchSink>> = Mutex::new(None);
static NOTICE_SINK: Mutex<Option<NoticeSink>> = Mutex::new(None);
static SINK_ACTIVE: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static CURRENT_JOB: AtomicU64 = AtomicU64::new(0);
static ENV_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn env_enabled() -> bool {
    *ENV_ENABLED.get_or_init(|| {
        matches!(
            std::env::var("MC_LAUNCHER_TUI_PROGRESS").as_deref(),
            Ok("1") | Ok("true") | Ok("yes") | Ok("on")
        )
    })
}

/// Install (or replace) the in-process progress sink.
pub fn set_sink(sink: Box<dyn Fn(TransferEvent) + Send + Sync + 'static>) {
    if let Ok(mut slot) = SINK.lock() {
        *slot = Some(Arc::from(sink));
        SINK_ACTIVE.store(true, Ordering::Release);
    }
}

/// Remove the in-process sink. Safe to call multiple times.
pub fn clear_sink() {
    if let Ok(mut slot) = SINK.lock() {
        *slot = None;
        SINK_ACTIVE.store(false, Ordering::Release);
    }
}

/// Install (or replace) the in-process batch progress sink.
pub fn set_batch_sink(sink: Box<dyn Fn(BatchEvent) + Send + Sync + 'static>) {
    if let Ok(mut slot) = BATCH_SINK.lock() {
        *slot = Some(Arc::from(sink));
    }
}

/// Remove the in-process batch sink.
pub fn clear_batch_sink() {
    if let Ok(mut slot) = BATCH_SINK.lock() {
        *slot = None;
    }
}

/// Install a sink for warnings raised deep inside backend code. The TUI turns
/// these into activity-log entries instead of printing over the alternate
/// screen; the CLI leaves it unset and prints normally.
pub fn set_notice_sink(sink: Box<dyn Fn(NoticeLevel, String) + Send + Sync + 'static>) {
    if let Ok(mut slot) = NOTICE_SINK.lock() {
        *slot = Some(Arc::from(sink));
    }
}

pub fn clear_notice_sink() {
    if let Ok(mut slot) = NOTICE_SINK.lock() {
        *slot = None;
    }
}

/// True when a frontend is consuming progress, either in-process or via a pipe.
pub fn capture_active() -> bool {
    SINK_ACTIVE.load(Ordering::Acquire) || env_enabled()
}

/// Reset the cooperative cancellation flag before a new job.
pub fn reset_cancel() {
    CANCEL.store(false, Ordering::SeqCst);
}

/// Ask the running transfer loop to stop at the next chunk boundary.
pub fn request_cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

pub fn is_cancelled() -> bool {
    CANCEL.load(Ordering::SeqCst)
}

/// Tag in-process progress with the job that owns it. A value of 0 means no
/// job is active and late updates are dropped by the frontend.
pub fn set_job(id: u64) {
    CURRENT_JOB.store(id, Ordering::SeqCst);
}

pub fn current_job() -> u64 {
    CURRENT_JOB.load(Ordering::SeqCst)
}

/// Publish one transfer update.
///
/// The sink is cloned out of the mutex before it runs: a sink that calls back
/// into `progress` (or blocks on a bounded channel) must not deadlock the
/// download workers, and a slow frontend must not serialise them.
pub fn transfer(id: &str, label: &str, bytes: u64, total: Option<u64>, done: bool) {
    let event = TransferEvent {
        id: id.to_string(),
        label: label.to_string(),
        bytes,
        total,
        done,
    };

    let sink = SINK.lock().ok().and_then(|slot| slot.clone());
    if let Some(sink) = sink {
        sink(event);
        return;
    }

    if env_enabled() {
        let payload = serde_json::json!({
            "kind": "progress",
            "id": event.id,
            "label": event.label,
            "bytes": event.bytes,
            "total": event.total,
            "done": event.done,
        });
        // A write error here only means the parent disappeared; never abort a
        // download because progress could not be reported.
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "@@MC_TUI@@{payload}");
        let _ = stderr.flush();
    }
}

/// Publish an aggregated batch progress update.
pub fn batch(event: BatchEvent) {
    let sink = BATCH_SINK.lock().ok().and_then(|slot| slot.clone());
    if let Some(sink) = sink {
        sink(event);
        return;
    }

    if env_enabled() {
        let payload = serde_json::json!({
            "kind": "batch",
            "label": event.label,
            "done_files": event.done_files,
            "total_files": event.total_files,
            "done_bytes": event.done_bytes,
            "total_bytes": event.total_bytes,
            "active_workers": event.active_workers,
            "source": event.source,
            "chunked": event.chunked,
            "retries": event.retries,
        });
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "@@MC_TUI@@{payload}");
        let _ = stderr.flush();
    }
}

/// Report a warning/error that happened in backend code.
pub fn notice(level: NoticeLevel, message: &str) {
    let sink = NOTICE_SINK.lock().ok().and_then(|slot| slot.clone());
    if let Some(sink) = sink {
        sink(level, message.to_string());
    } else if env_enabled() {
        let payload = serde_json::json!({
            "kind": "notice",
            "level": match level { NoticeLevel::Warn => "warn", NoticeLevel::Error => "error" },
            "text": message,
        });
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "@@MC_TUI@@{payload}");
        let _ = stderr.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    #[test]
    fn current_job_tag_round_trips() {
        set_job(0);
        assert_eq!(current_job(), 0);
        set_job(42);
        assert_eq!(current_job(), 42);
        set_job(0);
    }

    #[test]
    fn sink_receives_events_and_can_be_removed() {
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let seen_clone = seen.clone();
        set_sink(Box::new(move |event| {
            if let Ok(mut guard) = seen_clone.lock() {
                guard.push(event);
            }
        }));
        transfer("id", "Asset", 12, Some(20), false);
        assert_eq!(seen.lock().unwrap().len(), 1);
        clear_sink();
        transfer("id", "Asset", 20, Some(20), true);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn batch_sink_receives_events_and_can_be_removed() {
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let seen_clone = seen.clone();
        set_batch_sink(Box::new(move |event| {
            if let Ok(mut guard) = seen_clone.lock() {
                guard.push(event);
            }
        }));
        batch(BatchEvent {
            label: "Assets".into(),
            done_files: 5,
            total_files: 10,
            done_bytes: 500,
            total_bytes: 1000,
            active_workers: 4,
            source: "Official".into(),
            chunked: false,
            retries: 0,
        });
        assert_eq!(seen.lock().unwrap().len(), 1);
        clear_batch_sink();
        batch(BatchEvent {
            label: "Assets".into(),
            done_files: 10,
            total_files: 10,
            done_bytes: 1000,
            total_bytes: 1000,
            active_workers: 0,
            source: "Official".into(),
            chunked: false,
            retries: 0,
        });
        assert_eq!(seen.lock().unwrap().len(), 1);
    }
}
