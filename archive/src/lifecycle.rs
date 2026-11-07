//! Readiness shared by the IPC adapter and the ordered command executor.
//!
//! One run's identity and its lifecycle records also live here: a log line that
//! does not say which run it came from cannot be compared against the run that
//! produced it (`docs/LOGGING.md`, stage 1).

use bevy::prelude::Resource;
use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicU32, Ordering},
};
use tracing::info;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Phase {
    Starting,
    WaitingForPermission,
    Running,
    Stopping,
}

/// One daemon run's identity.
///
/// Every lifecycle record carries it, so a foreground run can be told apart
/// from the launchd one and one restart from the next. It is generated once, at
/// startup: a process id alone is not enough because a pid is reused, and a
/// timestamp alone is not enough because two runs can begin in the same
/// millisecond.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunId(String);

/// Separates two runs that share a pid and a millisecond.
static RUN_SEQUENCE: AtomicU32 = AtomicU32::new(0);

impl RunId {
    pub(crate) fn generate() -> Self {
        let sequence = RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        Self(format!("{:x}-{millis:x}-{sequence:x}", std::process::id()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

struct Inner {
    phase: AtomicU8,
    run_id: RunId,
}

#[derive(Clone, Resource)]
pub(crate) struct Lifecycle(Arc<Inner>);

impl Default for Lifecycle {
    fn default() -> Self {
        Self::new(RunId::generate(), Phase::Running)
    }
}

impl Lifecycle {
    pub(crate) fn starting() -> Self {
        Self::new(RunId::generate(), Phase::Starting)
    }

    fn new(run_id: RunId, phase: Phase) -> Self {
        Self(Arc::new(Inner {
            phase: AtomicU8::new(phase as u8),
            run_id,
        }))
    }

    /// The identity of the run this readiness belongs to.
    pub(crate) fn run_id(&self) -> &RunId {
        &self.0.run_id
    }

    pub(crate) fn set(&self, phase: Phase) {
        let _ = self
            .0
            .phase
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current != Phase::Stopping as u8).then_some(phase as u8)
            });
    }

    pub(crate) fn phase(&self) -> Phase {
        match self.0.phase.load(Ordering::Acquire) {
            0 => Phase::Starting,
            1 => Phase::WaitingForPermission,
            2 => Phase::Running,
            _ => Phase::Stopping,
        }
    }

    pub(crate) fn rejection(&self) -> Option<&'static str> {
        match self.phase() {
            Phase::Starting | Phase::WaitingForPermission => Some("not_ready"),
            Phase::Stopping => Some("shutting_down"),
            Phase::Running => None,
        }
    }
}

/// Stable names for a run's lifecycle records.
///
/// These are what a reader filters on, so they are constants rather than
/// message text: the message is for a human, the name is for a query. A name
/// outside this module is not a lifecycle record, and in particular no IPC
/// acknowledgement may borrow one — an accepted request is not a daemon
/// lifecycle event.
pub(crate) mod name {
    pub(crate) const STARTING: &str = "spool.run.starting";
    pub(crate) const READY: &str = "spool.run.ready";
    pub(crate) const STOPPING: &str = "spool.run.stopping";
    pub(crate) const STOPPED: &str = "spool.run.stopped";
    pub(crate) const SETUP_FAILED: &str = "spool.run.setup_failed";
}

/// The startup summary: exactly one per run, before anything else runs.
pub(crate) fn run_starting(run_id: &RunId, version: &'static str) {
    info!(
        name: name::STARTING,
        run_id = run_id.as_str(),
        version,
        pid = std::process::id(),
        "spool starting",
    );
}

/// The ready summary, once the world is running and serving. This is the only
/// record that describes the daemon as up.
pub(crate) fn run_ready(run_id: &RunId, startup_ms: u128) {
    info!(
        name: name::READY,
        run_id = run_id.as_str(),
        startup_ms,
        "spool ready",
    );
}

/// The exit summary, with the reason this run ended.
pub(crate) fn run_stopping(run_id: &RunId, reason: &'static str) {
    info!(
        name: name::STOPPING,
        run_id = run_id.as_str(),
        reason,
        "spool stopping",
    );
}

/// The last record of a run, after everything is down.
pub(crate) fn run_stopped(run_id: &RunId, reason: &'static str, uptime_ms: u128) {
    info!(
        name: name::STOPPED,
        run_id = run_id.as_str(),
        reason,
        uptime_ms,
        "spool stopped",
    );
}

/// A setup failure, recorded against this run before the process gives up.
pub(crate) fn run_setup_failed(run_id: &RunId, error: &crate::errors::Error) {
    tracing::error!(
        name: name::SETUP_FAILED,
        run_id = run_id.as_str(),
        %error,
        "spool setup failed",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    /// One captured record: its stable name, then its fields.
    type Record = (String, BTreeMap<String, String>);

    /// Captures each record's stable name with its fields, the way a reader
    /// would see them.
    #[derive(Clone, Default)]
    struct Records(Arc<Mutex<Vec<Record>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Records {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            struct Fields(BTreeMap<String, String>);
            impl tracing::field::Visit for Fields {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    self.0.insert(field.name().to_owned(), format!("{value:?}"));
                }
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    self.0.insert(field.name().to_owned(), value.to_owned());
                }
            }
            let mut fields = Fields(BTreeMap::new());
            event.record(&mut fields);
            self.0
                .lock()
                .unwrap()
                .push((event.metadata().name().to_owned(), fields.0));
        }
    }

    #[test]
    fn every_lifecycle_record_names_the_run_it_belongs_to() {
        use tracing_subscriber::prelude::*;

        let records = Records::default();
        let run = RunId::generate();
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(records.clone()),
            || {
                run_starting(&run, "0.0.0-test");
                run_ready(&run, 12);
                run_stopping(&run, "stop_requested");
                run_stopped(&run, "stop_requested", 40);
                run_setup_failed(&run, &crate::errors::Error::InvalidInput("boom".into()));
            },
        );

        let captured = records.0.lock().unwrap();
        let names = captured
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                name::STARTING,
                name::READY,
                name::STOPPING,
                name::STOPPED,
                name::SETUP_FAILED,
            ],
            "the run's records keep the order and the names a reader filters on"
        );
        for (record, fields) in &*captured {
            assert_eq!(
                fields.get("run_id").map(String::as_str),
                Some(run.as_str()),
                "{record} must name its run"
            );
        }
        let starting = &captured[0].1;
        assert_eq!(
            starting.get("version").map(String::as_str),
            Some("0.0.0-test")
        );
        assert!(
            starting.contains_key("pid"),
            "the startup summary names the process"
        );
        assert_eq!(
            captured[1].1.get("startup_ms").map(String::as_str),
            Some("12")
        );
        assert_eq!(
            captured[2].1.get("reason").map(String::as_str),
            Some("stop_requested")
        );
    }

    #[test]
    fn each_run_gets_its_own_identity() {
        assert_ne!(
            Lifecycle::starting().run_id(),
            Lifecycle::starting().run_id(),
            "two runs must not share one identity"
        );
        assert_ne!(Lifecycle::default().run_id(), Lifecycle::default().run_id());
        let shared = Lifecycle::starting();
        assert_eq!(
            shared.clone().run_id(),
            shared.run_id(),
            "clones share one run, not one identity per holder"
        );
    }

    #[test]
    fn run_ids_name_one_process_and_tell_runs_apart() {
        let first = RunId::generate();
        let second = RunId::generate();
        assert_ne!(first, second);
        assert!(
            first
                .as_str()
                .starts_with(&format!("{:x}", std::process::id())),
            "the run id begins with the pid that owns it: {}",
            first.as_str()
        );
    }

    /// No other module may borrow a run's lifecycle name.
    ///
    /// An IPC acknowledgement is not a daemon lifecycle event, and a name is the
    /// only thing a reader filters on, so a borrowed name would let a command
    /// receipt be read as "the daemon came up". The ack path runs on the IPC
    /// thread, where a test subscriber does not reach, so this reads the
    /// crate's sources instead of starting a daemon.
    #[test]
    fn only_the_lifecycle_module_owns_the_run_names() {
        const NAMES: [&str; 5] = [
            name::STARTING,
            name::READY,
            name::STOPPING,
            name::STOPPED,
            name::SETUP_FAILED,
        ];

        let mut directories = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut borrowed = Vec::new();
        while let Some(directory) = directories.pop() {
            for entry in std::fs::read_dir(&directory).expect("readable source tree") {
                let path = entry.expect("readable entry").path();
                if path.is_dir() {
                    directories.push(path);
                    continue;
                }
                let owned_here = path.file_name().is_some_and(|name| name == "lifecycle.rs");
                if owned_here || path.extension().is_none_or(|extension| extension != "rs") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("readable source");
                for name in NAMES {
                    if source.contains(&format!("\"{name}\"")) {
                        borrowed.push(format!("{} borrows {name}", path.display()));
                    }
                }
            }
        }
        assert!(
            borrowed.is_empty(),
            "a run lifecycle name is not an IPC acknowledgement: {borrowed:#?}"
        );
    }
}
