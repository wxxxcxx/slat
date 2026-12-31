use super::gaps::{
    SKIP_OFFSCREEN_AX_ENUMERATION, enumeration_gap, on_screen_window_counts, real_window_counts,
    skips_ax_enumeration,
};
use super::reads::GenerationReads;
use crate::window_snapshot::budget::{
    ApplicationResponsiveness, GenerationBudget, PidBudget, SNAPSHOT_PID_BUDGET, read_timeout,
    waited_out_its_slice,
};
use crate::window_snapshot::types::{EnumerationGapReason, WindowEnumerationGap, WindowSnapshot};
use slat_platform_api::legacy::{ProcessId, ReadError, Window};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// One generation, with the WindowServer inventory read injected.
///
/// The generation's clock starts *before* the inventory, because that read is
/// part of what the reconcile gate waits on. It cannot be interrupted, so its
/// elapsed time is charged to [`SNAPSHOT_GENERATION_BUDGET`] and merely leaves
/// less time for the applications.
pub(in crate::window_snapshot) fn capture_with<W, F>(
    enumerate: F,
    reads: &mut impl GenerationReads<Window = W>,
    clock: &dyn Fn() -> Instant,
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
) -> Result<WindowSnapshot, ReadError>
where
    F: FnOnce() -> Result<Vec<Window>, ReadError>,
{
    let budget = GenerationBudget::new(clock());
    let inventory_started = clock();
    let windows = enumerate()?;
    let inventory_elapsed = clock().saturating_duration_since(inventory_started);
    let mut snapshot = capture_generation(
        windows,
        reads,
        clock,
        current_invalidation_seq,
        responsiveness,
        resume_at,
        budget,
    )?;
    snapshot.inventory_elapsed = inventory_elapsed;
    Ok(snapshot)
}

/// Read one generation's facts within [`SNAPSHOT_GENERATION_BUDGET`].
///
/// Applications are read in PID order, starting at `resume_at` (the
/// application a previous generation ran out of time at) and wrapping around,
/// so the applications late in the order cannot stay unread generation after
/// generation. Each application's reads are bounded by [`SNAPSHOT_PID_BUDGET`]
/// and by the generation's remaining time, so one unresponsive process can
/// neither hold the generation nor starve every application behind it. An
/// application whose read is abandoned keeps its retained facts and is reported
/// as an [`EnumerationGapReason::UnresponsiveRead`] gap; its window facts stay
/// in the ledger at their previous generation (ADR-0032/ADR-0034).
pub(in crate::window_snapshot) fn capture_generation<W>(
    windows: Vec<Window>,
    reads: &mut impl GenerationReads<Window = W>,
    clock: &dyn Fn() -> Instant,
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
    budget: GenerationBudget,
) -> Result<WindowSnapshot, ReadError> {
    let own_pid = ProcessId(std::process::id() as i32);
    let real_window_counts = real_window_counts(&windows, own_pid);
    let on_screen_window_counts = on_screen_window_counts(&windows, own_pid);
    let pids = windows
        .iter()
        .map(|window| window.pid)
        .filter(|pid| *pid != own_pid && pid.0 > 0)
        .collect::<HashSet<_>>();
    let mut facts_by_window = HashMap::new();
    let mut facts_read_seq = HashMap::new();
    let mut errors_by_window = HashMap::new();
    let mut errors_by_pid = HashMap::new();
    let mut enumeration_gaps = Vec::new();
    let mut hidden_by_pid = HashMap::new();
    let mut bundle_ids_by_pid = HashMap::new();
    responsiveness.retain(&pids);
    let mut pids = pids.into_iter().collect::<Vec<_>>();
    pids.sort();
    // Resume where the previous generation ran out of time and wrap around, so
    // a fixed PID order cannot leave the same applications unread generation
    // after generation.
    let start = resume_at
        .map(|previous| pids.partition_point(|pid| *pid < previous))
        .unwrap_or(0);
    pids.rotate_left(start);
    // The application this generation could not finish, carried to the next
    // one. `None` means every application was read.
    let mut next_resume: Option<ProcessId> = None;

    for pid in pids {
        // Taken before the first read so any invalidation that lands while
        // this application is being read retires its facts at publish.
        let read_seq = current_invalidation_seq();
        let real_windows = real_window_counts.get(&pid).copied().unwrap_or(0);
        let on_screen_windows = on_screen_window_counts.get(&pid).copied().unwrap_or(0);
        let appkit_hidden = reads.app_is_hidden(pid);
        // One AppKit read per pid per generation. This is the shared per-pid
        // application fact cache; rules and multi-display ownership both read
        // it through the `WindowReading` port (no second read path).
        bundle_ids_by_pid.insert(pid, reads.bundle_identifier(pid));

        // An application with no Normal-layer window of real extent anywhere
        // in the session has no layout-writable window, so per-window facts
        // cannot matter. This is a structural property of the session-wide
        // inventory (ADR-0034 §1), not the display-scoped on-screen flag the
        // disabled prefilter below depends on: menu-bar agents, status-item
        // owners and shadow-only helpers hit it, and each otherwise costs an
        // `AXWindows` round trip in every generation (21 of 49 applications on
        // the 2026-11-25 measurement host). `CursorUIViewService` does *not*
        // hit it — the inventory reports real windows for it — so it relies on
        // the dormancy rule below.
        if real_windows == 0 {
            hidden_by_pid.insert(pid, appkit_hidden);
            continue;
        }

        // One of its real windows is on-screen again, so the read that was
        // structurally pointless is worth another attempt.
        responsiveness.wake_if_visible(pid, on_screen_windows, clock());

        if responsiveness.is_dormant(pid) {
            // It has never yielded a window element and none of its real
            // windows is on-screen: `AXWindows` cannot return a layout-writable
            // window. Reading it would only spend the generation's budget.
            hidden_by_pid.insert(pid, appkit_hidden);
            enumeration_gaps.push(WindowEnumerationGap {
                pid,
                real_windows,
                on_screen_windows,
                enumerated_windows: 0,
                reason: EnumerationGapReason::UnresponsiveRead,
            });
            continue;
        }

        if !responsiveness.may_read(pid, clock()) {
            // A recent read burned its messaging timeout. Paying another one
            // in every generation is what let one unresponsive process
            // dominate the capture; its facts stay retained instead.
            hidden_by_pid.insert(pid, appkit_hidden);
            enumeration_gaps.push(WindowEnumerationGap {
                pid,
                real_windows,
                on_screen_windows,
                enumerated_windows: 0,
                reason: EnumerationGapReason::UnresponsiveRead,
            });
            continue;
        }

        // The generation is spent. An unread application is not unresponsive,
        // so it gets no gap: its facts simply stay retained for the next
        // generation, which starts as soon as this one publishes. It does
        // become the next generation's starting point.
        if budget.expired(clock()) {
            next_resume.get_or_insert(pid);
            break;
        }

        // The application's slice is fixed here, before its first read: a slow
        // attribute cannot buy it a second timeout for the next one. A slice
        // clipped by the generation's remaining time is not the application's
        // own fault, so it is never evidence of an unresponsive process.
        let pid_had_full_slice = budget.remaining(clock()) >= SNAPSHOT_PID_BUDGET;
        let pid_budget = PidBudget::new(clock(), budget);
        // A slow `AXHidden` alone is not enough to call the application
        // unresponsive: it is one attribute, and an application that is busy
        // minimizing may miss it while still enumerating its windows fine. The
        // AppKit value is the fallback the old code OR-ed in anyway.
        let hidden_timeout = read_timeout(pid_budget, budget, clock());
        let hidden_started = clock();
        let ax_hidden = reads.application_is_hidden(pid, hidden_timeout);
        let hidden_waited = clock().saturating_duration_since(hidden_started);
        hidden_by_pid.insert(pid, appkit_hidden || ax_hidden.unwrap_or(false));
        if skips_ax_enumeration(SKIP_OFFSCREEN_AX_ENUMERATION, on_screen_windows) {
            // The read would be structurally empty. These windows are on
            // another Space (or off-screen), so they are not layout-writable
            // and their facts stay retained either way.
            if let Some(gap) = enumeration_gap(pid, real_windows, on_screen_windows, 0) {
                enumeration_gaps.push(gap);
            }
            continue;
        }
        if budget.expired(clock()) {
            next_resume.get_or_insert(pid);
            break;
        }
        // The application spent its whole slice on `AXHidden` without
        // answering, so the reads that produce the facts cannot run. That is
        // the same evidence a timed-out `AXWindows` gives.
        if pid_budget.exhausted(clock()) {
            // A slice clipped by the generation is not evidence about the
            // application: it is simply this generation's last one, and the
            // next generation starts with it.
            if pid_had_full_slice {
                if waited_out_its_slice(hidden_waited, hidden_timeout) {
                    responsiveness.record_timeout(pid, clock(), on_screen_windows);
                }
                enumeration_gaps.push(WindowEnumerationGap {
                    pid,
                    real_windows,
                    on_screen_windows,
                    enumerated_windows: 0,
                    reason: EnumerationGapReason::UnresponsiveRead,
                });
            } else {
                next_resume.get_or_insert(pid);
            }
            continue;
        }
        let elements_timeout = read_timeout(pid_budget, budget, clock());
        let elements_started = clock();
        let elements = match reads.window_elements(pid, elements_timeout) {
            Ok(elements) => {
                responsiveness.record_success(pid, elements.len(), clock());
                elements
            }
            Err(error) => {
                // `AXWindows` is the read that produces the facts. A read is
                // only evidence of an unresponsive process when it used the
                // application's own remaining slice; a read cut short by the
                // generation's remaining time is not the application's fault,
                // and `kAXErrorCannotComplete` comes back in well under a
                // millisecond and stays on the normal retry path.
                let waited = clock().saturating_duration_since(elements_started);
                if matches!(error, ReadError::Timeout(_))
                    && pid_had_full_slice
                    && waited_out_its_slice(waited, elements_timeout)
                {
                    responsiveness.record_timeout(pid, clock(), on_screen_windows);
                    // The read was abandoned, so this generation has no fact
                    // for it. Say so once, with the same shape a skipped
                    // application gets, instead of leaving readers to infer it
                    // from a missing key.
                    enumeration_gaps.push(WindowEnumerationGap {
                        pid,
                        real_windows,
                        on_screen_windows,
                        enumerated_windows: 0,
                        reason: EnumerationGapReason::UnresponsiveRead,
                    });
                }
                if budget.expired(clock()) {
                    next_resume.get_or_insert(pid);
                }
                errors_by_pid.insert(pid, error);
                continue;
            }
        };
        if let Some(gap) = enumeration_gap(pid, real_windows, on_screen_windows, elements.len()) {
            enumeration_gaps.push(gap);
        }
        for element in elements {
            // The budget can run out between two windows of the same
            // application (an unresponsive window is expensive even when the
            // application element answered). Stop rather than overrun, and
            // resume this application next generation.
            let id_timeout = read_timeout(pid_budget, budget, clock());
            if id_timeout.is_zero() {
                next_resume.get_or_insert(pid);
                break;
            }
            match reads.window_id(&element, id_timeout) {
                Ok(Some(window_id)) => {
                    let facts_timeout = read_timeout(pid_budget, budget, clock());
                    if facts_timeout.is_zero() {
                        next_resume.get_or_insert(pid);
                        break;
                    }
                    match reads.read_facts(&element, facts_timeout) {
                        Ok(facts) => {
                            facts_by_window.insert(window_id, facts);
                            facts_read_seq.insert(window_id, read_seq);
                        }
                        Err(error) => {
                            errors_by_window.insert(window_id, error);
                        }
                    }
                }
                Ok(None) => {}
                // Without a window id the fact cannot be keyed; the read is
                // simply missing this generation.
                Err(_) => {}
            }
        }
    }
    // Carry the application this generation could not finish to the next one.
    *resume_at = next_resume;
    enumeration_gaps.sort_by_key(|gap| gap.pid);

    // Focus is one user-facing application and normally answers at once. It is
    // still bounded: if the generation has no time left, report a timeout so
    // the publisher keeps the previous focus fact instead of adopting an
    // unknown one.
    let focused = if budget.expired(clock()) {
        Err(ReadError::Timeout(
            "AX focus read after the capture generation budget".into(),
        ))
    } else {
        reads.focused(budget.remaining(clock()))
    };
    let windows_by_id = windows
        .iter()
        .cloned()
        .map(|window| (window.id, window))
        .collect();

    Ok(WindowSnapshot {
        captured_at: clock(),
        request_id: 0,
        invalidation_epoch: 0,
        windows,
        windows_by_id,
        facts_by_window,
        facts_read_seq,
        facts_age_by_window: HashMap::new(),
        errors_by_window,
        errors_by_pid,
        enumeration_gaps,
        hidden_by_pid,
        bundle_ids_by_pid,
        focused,
        capture_error: None,
        inventory_elapsed: Duration::ZERO,
    })
}
