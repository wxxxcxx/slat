use super::core::RestoreCore;
use super::core::ScreenAreas;
use super::diagnostics::CollectingDiagnostics;
use super::types::{
    RESTORE_ATTEMPTS, RESTORE_DEADLINE, RESTORE_MAX_PARALLEL_APPS, RESTORE_SETTLE, RestoreGroup,
    group_windows_by_pid,
};
use crate::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading,
    LogicalWindowId, ProcessId, WindowReading, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

/// The wall-clock budget one parallel restore pass was given.
///
/// The budget bounds *starting* new per-window work. A group already inside an
/// Accessibility call cannot be interrupted from safe Rust; that call returns
/// on the adapter's own bound (`MESSAGING_TIMEOUT_SECONDS` / the bounded
/// off-Space scan), so a hung application can overrun the deadline by at most
/// one such call per worker while every other group keeps running. Every
/// window the spent budget leaves unattempted is counted as unrestored and
/// recorded once per group.
#[derive(Clone, Copy)]
pub(super) struct RestoreDeadline {
    at: Instant,
    started: Instant,
    budget: Duration,
}

impl RestoreDeadline {
    fn new(started: Instant, budget: Duration) -> Self {
        Self {
            at: started + budget,
            started,
            budget,
        }
    }

    pub(super) fn spent(self) -> bool {
        Instant::now() >= self.at
    }

    /// One record for the windows a spent budget leaves unattempted.
    pub(super) fn report(
        self,
        diagnostics: &dyn DiagnosticsReporting,
        pid: Option<ProcessId>,
        remaining: usize,
    ) {
        let mut fields = BTreeMap::new();
        if let Some(pid) = pid {
            fields.insert("pid".into(), pid.0.to_string());
        }
        fields.insert("remaining_windows".into(), remaining.to_string());
        fields.insert("deadline_ms".into(), self.budget.as_millis().to_string());
        fields.insert(
            "elapsed_ms".into(),
            self.started.elapsed().as_millis().to_string(),
        );
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Error,
            "restore deadline exceeded",
            fields,
            BTreeMap::new(),
        ));
    }
}

/// Restore that runs one worker per application.
///
/// The per-window work is the same [`RestoreCore`] the sequential
/// [`super::RestoreService`] uses; only the scheduling differs. Groups run
/// concurrently, at most [`RESTORE_MAX_PARALLEL_APPS`] at a time, and each
/// group's windows run in order. A group that takes too long is abandoned at
/// the pass deadline: its remaining windows are counted as unrestored and
/// diagnosed once, so one slow application cannot extend the shutdown beyond
/// the deadline or hide behind a clean exit.
///
/// Diagnostics are collected inside each worker and emitted after the workers
/// join, in group order. The sink is therefore never touched concurrently, and
/// a run's lines do not depend on which worker finished first.
pub struct ParallelRestoreService<'a> {
    desktop: &'a (dyn WindowReading + Sync),
    displays: &'a (dyn DisplayAndSpaceReading + Sync),
    writer: &'a (dyn WindowWriting + Sync),
    diagnostics: &'a (dyn DiagnosticsReporting + Sync),
    attempts: usize,
    settle: Duration,
    deadline: Duration,
    max_parallel: usize,
}

impl<'a> ParallelRestoreService<'a> {
    pub fn new(
        desktop: &'a (dyn WindowReading + Sync),
        displays: &'a (dyn DisplayAndSpaceReading + Sync),
        writer: &'a (dyn WindowWriting + Sync),
        diagnostics: &'a (dyn DiagnosticsReporting + Sync),
    ) -> Self {
        Self {
            desktop,
            displays,
            writer,
            diagnostics,
            attempts: RESTORE_ATTEMPTS,
            settle: RESTORE_SETTLE,
            deadline: RESTORE_DEADLINE,
            max_parallel: RESTORE_MAX_PARALLEL_APPS,
        }
    }

    pub fn with_policy(mut self, attempts: usize, settle: Duration) -> Self {
        self.attempts = attempts.max(1);
        self.settle = settle;
        self
    }

    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    pub fn with_max_parallel(mut self, max_parallel: usize) -> Self {
        self.max_parallel = max_parallel.max(1);
        self
    }

    pub fn graceful_restore(
        &self,
        managed: &[LogicalWindowId],
        parked: &[LogicalWindowId],
    ) -> usize {
        let started = Instant::now();
        let core = self.core();
        let areas = core.screen_areas(self.diagnostics);
        let parked = parked.iter().copied().collect::<BTreeSet<_>>();
        let deadline = RestoreDeadline::new(started, self.deadline);
        let Some(plan) = core.plan(managed, &parked, &areas, self.diagnostics) else {
            // As in the sequential service: the identity-only fallback can
            // still move parked windows, but the unreadable inventory leaves
            // the pass incomplete. One count for the failed read keeps that
            // fact visible to `slat quit` (ADR-0032).
            return 1 + core.restore_without_inventory(
                &parked,
                &areas,
                self.diagnostics,
                Some(deadline),
            );
        };
        let groups = group_windows_by_pid(
            plan.candidates
                .iter()
                .map(|window_id| (*window_id, plan.pid_of.get(window_id).copied())),
        );
        let outcomes = self.run_groups(&groups, &parked, &areas, deadline);
        let mut unrestored = 0;
        for outcome in outcomes {
            for event in outcome.events {
                self.diagnostics.report(event);
            }
            unrestored += outcome.unrestored;
        }
        let mut fields = BTreeMap::new();
        fields.insert("candidates".into(), plan.candidates.len().to_string());
        fields.insert("groups".into(), groups.len().to_string());
        fields.insert("max_parallel".into(), self.max_parallel.to_string());
        fields.insert(
            "elapsed_ms".into(),
            started.elapsed().as_millis().to_string(),
        );
        fields.insert("unrestored".into(), unrestored.to_string());
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Debug,
            "restore ran per application",
            fields,
            BTreeMap::new(),
        ));
        unrestored
    }

    fn core(&self) -> RestoreCore<'_> {
        RestoreCore {
            desktop: self.desktop,
            displays: self.displays,
            writer: self.writer,
            attempts: self.attempts,
            settle: self.settle,
        }
    }

    fn run_groups(
        &self,
        groups: &[RestoreGroup],
        parked: &BTreeSet<LogicalWindowId>,
        areas: &ScreenAreas,
        deadline: RestoreDeadline,
    ) -> Vec<GroupRestore> {
        if groups.is_empty() {
            return Vec::new();
        }
        let queue = Mutex::new(groups.iter().enumerate().collect::<VecDeque<_>>());
        let outcomes = Mutex::new(Vec::with_capacity(groups.len()));
        let workers = self.max_parallel.min(groups.len());
        thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let next = queue
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .pop_front();
                        let Some((index, group)) = next else {
                            break;
                        };
                        let diagnostics = CollectingDiagnostics::new(self.diagnostics);
                        let unrestored =
                            self.restore_group(group, parked, areas, deadline, &diagnostics);
                        outcomes
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .push(GroupRestore {
                                index,
                                unrestored,
                                events: diagnostics.into_events(),
                            });
                    }
                });
            }
        });
        let mut outcomes = outcomes
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        outcomes.sort_by_key(|outcome| outcome.index);
        outcomes
    }

    fn restore_group(
        &self,
        group: &RestoreGroup,
        parked: &BTreeSet<LogicalWindowId>,
        areas: &ScreenAreas,
        deadline: RestoreDeadline,
        diagnostics: &CollectingDiagnostics<'_>,
    ) -> usize {
        let core = self.core();
        let mut unrestored = 0;
        for (position, window_id) in group.windows.iter().enumerate() {
            if deadline.spent() {
                let remaining = group.windows.len() - position;
                deadline.report(diagnostics, group.pid, remaining);
                unrestored += remaining;
                break;
            }
            if core.restore_window(*window_id, parked.contains(window_id), areas, diagnostics) {
                unrestored += 1;
            }
        }
        unrestored
    }
}

struct GroupRestore {
    index: usize,
    unrestored: usize,
    events: Vec<DiagnosticEvent>,
}
