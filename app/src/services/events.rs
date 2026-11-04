use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::services::server::metrics::ServerMetrics;

/// Console ownership survives process exit, but never buffer/root replacement.
/// Queued UI deliveries recheck this same monotonic token after supersession.
#[derive(Clone, Debug)]
pub struct ConsoleScope {
    pub root: std::path::PathBuf,
    pub session: std::time::Instant,
    id: String,
    current: Arc<AtomicBool>,
    superseded: Arc<tokio::sync::Notify>,
}
impl ConsoleScope {
    pub(crate) fn new(id: &str, root: std::path::PathBuf, session: std::time::Instant) -> Self {
        Self {
            root,
            session,
            id: id.into(),
            current: Arc::new(AtomicBool::new(true)),
            superseded: Arc::new(tokio::sync::Notify::new()),
        }
    }
    pub fn is_current_for(&self, id: &str) -> bool {
        self.id == id && self.current.load(Ordering::Acquire)
    }
    pub(crate) fn invalidate(&self) {
        self.current.store(false, Ordering::Release);
        self.superseded.notify_waiters();
    }
    pub(crate) async fn superseded(&self) {
        let notified = self.superseded.notified();
        tokio::pin!(notified);
        let _ = notified.as_mut().enable();
        if self.current.load(Ordering::Acquire) {
            notified.await;
        }
    }
}

/// UI-facing event boundary for the service layer.
///
/// Services report progress (downloads, imports, server lifecycle, console
/// output) through this trait instead of talking to a concrete GUI runtime.
/// The Slint bridge drains ChannelSink into its UI event loop. Console and
/// player ownership tokens remain attached through queued deliveries.
pub trait EventSink: Send + Sync + 'static {
    /// Former "server-status" event. `state`: "running" | "stopping" | "stopped".
    fn status(&self, id: &str, state: &str, code: Option<i32>);
    /// Former "server:{id}:console" event — every stdout/stderr line.
    fn console_line(&self, id: &str, line: String);
    /// Atomically recorded console line, including its snapshot sequence.
    /// Existing sinks remain source compatible through the default adapter.
    fn console_record(&self, id: &str, sequence: u64, line: String) {
        let _ = sequence;
        self.console_line(id, line);
    }
    fn console_scoped(&self, id: &str, sequence: u64, line: String, scope: ConsoleScope) {
        if scope.is_current_for(id) {
            self.console_record(id, sequence, line);
        }
    }
    /// Former "server-players" event.
    fn players(&self, id: &str, names: Vec<String>, max: i32);
    fn players_scoped(
        &self,
        id: &str,
        names: Vec<String>,
        max: i32,
        root: std::path::PathBuf,
        session: std::time::Instant,
    ) {
        let _ = (root, session);
        self.players(id, names, max);
    }
    /// Former "server-exit" event (spontaneous exit, expected=false).
    fn exit(&self, id: &str, code: Option<i32>);
    /// Former "server-metrics" event.
    fn metrics(&self, metrics: ServerMetrics);
    /// Former "server-stage" event (creation / version change / forge install).
    fn stage(&self, id: &str, stage: &str);
    /// Former "imp:progress" event.
    fn import_stage(&self, id: &str, stage: &str);
    /// Former "download:progress" event.
    fn progress(&self, key: &str, received: u64, total: u64, percent: f64);
}

/// An [`EventSink`] shared with background tasks that outlive the call
/// (console readers, crash watchdog, metrics poller).
pub type SharedSink = Arc<dyn EventSink>;

/// Every event an [`EventSink`] can deliver, in a runtime-agnostic shape.
#[derive(Debug, Clone)]
pub enum SinkEvent {
    Status {
        id: String,
        state: String,
        code: Option<i32>,
    },
    ConsoleLine {
        id: String,
        line: String,
    },
    ConsoleRecord {
        id: String,
        sequence: u64,
        line: String,
    },
    ConsoleScoped {
        id: String,
        sequence: u64,
        line: String,
        scope: ConsoleScope,
    },
    Players {
        id: String,
        names: Vec<String>,
        max: i32,
    },
    PlayersScoped {
        id: String,
        names: Vec<String>,
        max: i32,
        root: std::path::PathBuf,
        session: std::time::Instant,
    },
    Exit {
        id: String,
        code: Option<i32>,
    },
    Metrics(ServerMetrics),
    Stage {
        id: String,
        stage: String,
    },
    ImportStage {
        id: String,
        stage: String,
    },
    Progress {
        key: String,
        received: u64,
        total: u64,
        percent: f64,
    },
}

/// An [`EventSink`] that forwards every call into an unbounded mpsc channel
/// as [`SinkEvent`]s. Intended as the bridge into a GUI event loop: spawn a
/// consumer that drains the receiver and forwards to the UI thread.
pub struct ChannelSink {
    tx: tokio::sync::mpsc::UnboundedSender<SinkEvent>,
}

impl ChannelSink {
    /// Creates a sink paired with the receiver that yields all forwarded events.
    pub fn channel() -> (Self, tokio::sync::mpsc::UnboundedReceiver<SinkEvent>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        (Self { tx }, rx)
    }
}

impl EventSink for ChannelSink {
    fn console_scoped(&self, id: &str, sequence: u64, line: String, scope: ConsoleScope) {
        let _ = self.tx.send(SinkEvent::ConsoleScoped {
            id: id.into(),
            sequence,
            line,
            scope,
        });
    }
    fn players_scoped(
        &self,
        id: &str,
        names: Vec<String>,
        max: i32,
        root: std::path::PathBuf,
        session: std::time::Instant,
    ) {
        let _ = self.tx.send(SinkEvent::PlayersScoped {
            id: id.into(),
            names,
            max,
            root,
            session,
        });
    }
    fn console_record(&self, id: &str, sequence: u64, line: String) {
        let _ = self.tx.send(SinkEvent::ConsoleRecord {
            id: id.into(),
            sequence,
            line,
        });
    }
    fn status(&self, id: &str, state: &str, code: Option<i32>) {
        let _ = self.tx.send(SinkEvent::Status {
            id: id.to_string(),
            state: state.to_string(),
            code,
        });
    }

    fn console_line(&self, id: &str, line: String) {
        let _ = self.tx.send(SinkEvent::ConsoleLine {
            id: id.to_string(),
            line,
        });
    }

    fn players(&self, id: &str, names: Vec<String>, max: i32) {
        let _ = self.tx.send(SinkEvent::Players {
            id: id.to_string(),
            names,
            max,
        });
    }

    fn exit(&self, id: &str, code: Option<i32>) {
        let _ = self.tx.send(SinkEvent::Exit {
            id: id.to_string(),
            code,
        });
    }

    fn metrics(&self, metrics: ServerMetrics) {
        let _ = self.tx.send(SinkEvent::Metrics(metrics));
    }

    fn stage(&self, id: &str, stage: &str) {
        let _ = self.tx.send(SinkEvent::Stage {
            id: id.to_string(),
            stage: stage.to_string(),
        });
    }

    fn import_stage(&self, id: &str, stage: &str) {
        let _ = self.tx.send(SinkEvent::ImportStage {
            id: id.to_string(),
            stage: stage.to_string(),
        });
    }

    fn progress(&self, key: &str, received: u64, total: u64, percent: f64) {
        let _ = self.tx.send(SinkEvent::Progress {
            key: key.to_string(),
            received,
            total,
            percent,
        });
    }
}

/// A fallback [`EventSink`] that logs every event as a single line on stderr.
/// Available to non-GUI service consumers and diagnostics; production uses
/// the channel bridge. This adapter is not a serialized IPC payload.
#[derive(Clone, Default)]
pub struct StderrSink;

impl StderrSink {
    pub fn new() -> Self {
        Self
    }
}

impl EventSink for StderrSink {
    fn status(&self, id: &str, state: &str, code: Option<i32>) {
        eprintln!("[event] status id={id} state={state} code={code:?}");
    }

    fn console_line(&self, id: &str, line: String) {
        eprintln!("[event] console id={id} line={line}");
    }

    fn players(&self, id: &str, names: Vec<String>, max: i32) {
        eprintln!("[event] players id={id} online={} max={max}", names.len());
    }

    fn exit(&self, id: &str, code: Option<i32>) {
        eprintln!("[event] exit id={id} code={code:?}");
    }

    fn metrics(&self, metrics: ServerMetrics) {
        eprintln!(
            "[event] metrics id={} cpu={:?} mem={:?} sys-cpu={} sys-mem={}/{}",
            metrics.id,
            metrics.cpu_percent,
            metrics.mem_bytes,
            metrics.system_cpu_percent,
            metrics.system_mem_used,
            metrics.system_mem_total
        );
    }

    fn stage(&self, id: &str, stage: &str) {
        eprintln!("[event] stage id={id} stage={stage}");
    }

    fn import_stage(&self, id: &str, stage: &str) {
        eprintln!("[event] import id={id} stage={stage}");
    }

    fn progress(&self, key: &str, received: u64, total: u64, percent: f64) {
        eprintln!("[event] progress key={key} {received}/{total} ({percent:.1}%)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics() -> ServerMetrics {
        ServerMetrics {
            id: "srv".into(),
            cpu_percent: Some(12.5),
            mem_bytes: Some(1024),
            system_cpu_percent: 40.0,
            system_mem_used: 2048,
            system_mem_total: 4096,
        }
    }

    #[tokio::test]
    async fn channel_sink_forwards_all_variants_in_order() {
        let (sink, mut rx) = ChannelSink::channel();

        sink.status("srv", "running", None);
        sink.console_line("srv", "line one".to_string());
        sink.players("srv", vec!["Alice".to_string()], 20);
        sink.exit("srv", Some(1));
        sink.metrics(metrics());
        sink.stage("srv", "downloading-core");
        sink.import_stage("srv", "done");
        sink.progress("server:srv:core", 100, 200, 50.0);

        match rx.try_recv() {
            Ok(SinkEvent::Status { id, state, code }) => {
                assert_eq!(id, "srv");
                assert_eq!(state, "running");
                assert_eq!(code, None);
            }
            other => panic!("expected Status, got {other:?}"),
        }
        match rx.try_recv() {
            Ok(SinkEvent::ConsoleLine { id, line }) => {
                assert_eq!(id, "srv");
                assert_eq!(line, "line one");
            }
            other => panic!("expected ConsoleLine, got {other:?}"),
        }
        match rx.try_recv() {
            Ok(SinkEvent::Players { id, names, max }) => {
                assert_eq!(id, "srv");
                assert_eq!(names, vec!["Alice".to_string()]);
                assert_eq!(max, 20);
            }
            other => panic!("expected Players, got {other:?}"),
        }
        match rx.try_recv() {
            Ok(SinkEvent::Exit { id, code }) => {
                assert_eq!(id, "srv");
                assert_eq!(code, Some(1));
            }
            other => panic!("expected Exit, got {other:?}"),
        }
        match rx.try_recv() {
            Ok(SinkEvent::Metrics(m)) => {
                assert_eq!(m.id, "srv");
                assert_eq!(m.cpu_percent, Some(12.5));
                assert_eq!(m.mem_bytes, Some(1024));
                assert_eq!(m.system_cpu_percent, 40.0);
                assert_eq!(m.system_mem_used, 2048);
                assert_eq!(m.system_mem_total, 4096);
            }
            other => panic!("expected Metrics, got {other:?}"),
        }
        match rx.try_recv() {
            Ok(SinkEvent::Stage { id, stage }) => {
                assert_eq!(id, "srv");
                assert_eq!(stage, "downloading-core");
            }
            other => panic!("expected Stage, got {other:?}"),
        }
        match rx.try_recv() {
            Ok(SinkEvent::ImportStage { id, stage }) => {
                assert_eq!(id, "srv");
                assert_eq!(stage, "done");
            }
            other => panic!("expected ImportStage, got {other:?}"),
        }
        match rx.try_recv() {
            Ok(SinkEvent::Progress {
                key,
                received,
                total,
                percent,
            }) => {
                assert_eq!(key, "server:srv:core");
                assert_eq!(received, 100);
                assert_eq!(total, 200);
                assert!((percent - 50.0).abs() < f64::EPSILON);
            }
            other => panic!("expected Progress, got {other:?}"),
        }

        // The channel is empty once everything was drained.
        assert!(rx.try_recv().is_err());
    }
}
