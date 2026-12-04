//! The layout landing: the one write sink for preview decisions.
//!
//! Both passes' `apply_*_preview_with_transitions` entry points resolve their
//! entries into [`LandingEntry`]s — the settled diff action or the
//! presentation strategy's decision, whichever produced them — and hand them
//! to [`land`]. The landing owns every behavior the two passes used to carry
//! twice: the report bookkeeping, the presentation begin leg, the instant
//! write sink, and the memory policy. The passes differ only in the
//! [`CommitPolicy`] they pass and in how they resolve decisions.

use super::effect::{LayoutEffect, WriteNote, apply_effect, finish_effect, prepare_effect};
use super::reconcile::{LayoutMemory, report_clamped, report_error, report_frame_mismatch};
use super::report::{LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus};
use super::transitions::{FrameTransition, cover_and_park};
use crate::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, NodeId, PassFacts, PresentationBegin,
    Rect, StandInPresenter, WindowId, WindowLimits, WindowWriting, WriteIntent,
};
use std::collections::{BTreeMap, HashMap};

/// One entry's landing decision, after the pass's own policy has spoken: the
/// settled diff action or the presentation strategy's decision, mapped onto
/// the same vocabulary. [`land`] executes it.
pub(in crate::layout) enum Landing {
    /// The window animates toward this same target; writing it would fight
    /// the stand-in's timeline. The write happens when the timeline finishes,
    /// so the pass reports the entry as already at its target.
    Hold,
    /// Hand the window to a (new) transition timeline: cover, park once,
    /// begin. A `running` timeline re-targets from the stand-in's current
    /// rect without parking again — the real window is already offscreen.
    /// `skipped_report` additionally reports the running re-target as a
    /// skipped entry: the interactive pass accounts for every entry, while
    /// the settled reflow omits it (the entry is owned by the running
    /// timeline, not skipped by this pass).
    Begin {
        from: Rect,
        running: bool,
        skipped_report: bool,
    },
    /// Commit one ordinary write through the sink (ADR-0044 §1): the
    /// size→pos→size protocol is unchanged — only the write intent differs.
    /// An `Animated` intent (stamped on the entry's transition by the settled
    /// adapter) leaves the enhanced-UI no-animation guard off so the
    /// application tweens the frame over its measured bound, and stamps the
    /// report's transition kind so the engine host arms the bounded
    /// reconciliation exemption around the tween (ADR-0044 §4).
    Write(Commit),
    /// The live frame already matches the target: no write this pass. The
    /// stand-in settle (prepare + finish) still runs while Layout Memory has
    /// not recorded this effect.
    SettleInPlace {
        needs_standin_settle: bool,
        state_label: &'static str,
    },
    /// No write: the window was absent or unreadable when its facts were
    /// read, or the application is clamping the write.
    Skip(SkipKind),
}

/// The write commit's payload: why the report marks the window written, and
/// whether the write retries a frame mismatch the memory has already counted.
pub(in crate::layout) struct Commit {
    pub(in crate::layout) reason: LayoutWindowReason,
    pub(in crate::layout) mismatch: Option<MismatchRetry>,
}

/// No-write outcomes the landing reports without a presentation decision.
pub(in crate::layout) enum SkipKind {
    AlreadyAtTarget,
    WindowUnavailable {
        /// `true` when the window's live facts could not be read (distinct
        /// from absent: the report also lists it as unreadable).
        unreadable: bool,
    },
    ApplicationClamped {
        retry: MismatchRetry,
        first_report: bool,
    },
}

/// The per-pass facts one stalled-write diagnostic reports: the same shape
/// the settled preview carries in its retry and clamp contexts.
pub(in crate::layout) struct MismatchRetry {
    pub(in crate::layout) streak: usize,
    pub(in crate::layout) live_frame: Option<Rect>,
    pub(in crate::layout) limits: Option<WindowLimits>,
}

/// One entry handed to [`land`]: the window, its target effect and reported
/// transition, and the decision. `title` is the window's live title for
/// diagnostics — the settled preview carries it from its fact read; the
/// interactive pass does not read titles (its facts come from Layout
/// Memory) and passes `None`.
pub(in crate::layout) struct LandingEntry {
    pub(in crate::layout) window_id: WindowId,
    pub(in crate::layout) effect: LayoutEffect,
    pub(in crate::layout) transition: FrameTransition,
    pub(in crate::layout) title: Option<String>,
    pub(in crate::layout) landing: Landing,
}

/// What the landing remembers in Layout Memory after committing one entry.
/// The settled reflow records the applied effect even when the write
/// refused — except a parked proxy the refused write would have un-parked —
/// so the next pass judges the frame mismatch against the refused target
/// (ADR-0006's effect semantics; the bounded retry lives in Layout Memory).
/// The interactive pass only remembers accepted writes: its windows are
/// re-evaluated and rewritten every pass, and a remembered refusal would
/// stop the rewrite.
pub(in crate::layout) struct CommitPolicy {
    record_on_refuse: bool,
    record_live_frame: bool,
}

impl CommitPolicy {
    /// The settled reflow's policy: refused writes are remembered (minus the
    /// parked-proxy case), and the live frame stays the preview's own fact
    /// read.
    pub(in crate::layout) fn settled_reflow() -> Self {
        Self {
            record_on_refuse: true,
            record_live_frame: false,
        }
    }

    /// The interactive pass's policy: accepted writes only, and the written
    /// frame becomes the live frame the pass's cached facts claim.
    pub(in crate::layout) fn interactive() -> Self {
        Self {
            record_on_refuse: false,
            record_live_frame: true,
        }
    }
}

/// Execute the resolved landing decisions in entry order — exactly the
/// sequence the pre-split pass issued — with the stand-in prepare/finish of
/// every window still bracketing that window's own write.
#[allow(clippy::too_many_arguments)]
pub(in crate::layout) fn land(
    entries: Vec<LandingEntry>,
    layouts: HashMap<NodeId, Rect>,
    fact_read_errors: usize,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    facts: PassFacts,
    policy: CommitPolicy,
) -> (LayoutPassReport, Vec<PresentationBegin>) {
    let mut report = LayoutPassReport {
        layouts,
        ..LayoutPassReport::default()
    };
    report.errors += fact_read_errors;
    let mut begins = Vec::new();
    for entry in entries {
        let LandingEntry {
            window_id,
            effect,
            transition,
            title,
            landing,
        } = entry;
        let title = title.as_deref();
        match landing {
            Landing::Hold | Landing::Skip(SkipKind::AlreadyAtTarget) => {
                skip_entry(
                    &mut report,
                    window_id,
                    transition,
                    LayoutWindowReason::AlreadyAtTarget,
                    false,
                    false,
                );
            }
            Landing::Begin {
                from,
                running,
                skipped_report,
            } => {
                // ADR-0021 enter order: cover first, then park once, so the
                // cover may leave the old rect without exposing the real
                // window (ticket 07 semantics). A running timeline re-targets
                // from the stand-in's current rect without parking again —
                // the real window is already offscreen.
                let to = effect.frame();
                if running {
                    begins.push(PresentationBegin {
                        window_id,
                        from,
                        to,
                    });
                    if skipped_report {
                        skip_entry(
                            &mut report,
                            window_id,
                            transition,
                            LayoutWindowReason::AlreadyAtTarget,
                            false,
                            false,
                        );
                    }
                    continue;
                }
                // A resident proxy's flight (ADR-0044 §1, 2026-12-04
                // Amendment) starts from a cover that is already up: no
                // `cover_and_park` — its present would teleport the proxy
                // and cancel the very flight this pass just decided
                // (adjudication 4). The proxy keeps showing the container
                // at its current rect while it tweens to `to`; the real
                // window's new offscreen park is invisible and instant.
                // A resident proxy whose evaluation flipped to a fitting
                // real window (the landing branch) needs no park either —
                // the real window is already parked offscreen by the proxy
                // state, and the two-phase landing writes it at the
                // endpoint. Only the park-effect bookkeeping and the
                // snapshot registration (the target may have changed
                // aspect/size with the container) run here.
                if memory.has_standin_proxy(window_id) {
                    match effect {
                        LayoutEffect::SnapshotProxy { .. } => {
                            if let Some(target) = effect.snapshot_target() {
                                standins.register_snapshot(window_id, target);
                            }
                            if let Some(park_at) = effect.snapshot_offscreen_rect() {
                                let result = writer
                                    .write(window_id, WriteIntent::park(park_at))
                                    .inspect_err(|error| {
                                        report_error(
                                            diagnostics,
                                            "transition park write refused",
                                            window_id,
                                            error.to_string(),
                                            title,
                                            &mut report,
                                        );
                                    });
                                if result.is_ok() {
                                    memory.record_applied(window_id, effect);
                                    begins.push(PresentationBegin {
                                        window_id,
                                        from,
                                        to,
                                    });
                                }
                            } else {
                                begins.push(PresentationBegin {
                                    window_id,
                                    from,
                                    to,
                                });
                            }
                        }
                        // The flight will land the real window at the
                        // endpoint (FlightIntent::Land); nothing to stage.
                        LayoutEffect::PlaceRealWindow(_) => {
                            begins.push(PresentationBegin {
                                window_id,
                                from,
                                to,
                            });
                        }
                        // Unreachable for a resident proxy (the preview
                        // never hands one a `ParkedRealWindow` without a
                        // flight in progress); writing instantly is the
                        // same degradation a lost memory would take.
                        LayoutEffect::ParkedRealWindow { .. } => {
                            let result = apply_effect(
                                window_id,
                                WriteNote {
                                    title,
                                    kind: transition.kind,
                                },
                                effect,
                                writer,
                                diagnostics,
                                standins,
                                &mut report,
                            );
                            if result.is_ok() {
                                memory.record_applied(window_id, effect);
                            }
                        }
                    }
                    continue;
                }
                match cover_and_park(window_id, from, to, &facts, writer, standins) {
                    Ok(()) => begins.push(PresentationBegin {
                        window_id,
                        from,
                        to,
                    }),
                    Err(error) => {
                        // The cover stays over the window where it is; no
                        // timeline starts, and the next reconcile converges
                        // the container.
                        report_error(
                            diagnostics,
                            "transition park write refused",
                            window_id,
                            error.to_string(),
                            title,
                            &mut report,
                        );
                    }
                }
            }
            Landing::Write(commit) => {
                if let Some(mismatch) = commit.mismatch {
                    report_frame_mismatch(
                        diagnostics,
                        window_id,
                        effect,
                        mismatch.live_frame,
                        mismatch.limits,
                        mismatch.streak,
                        &mut report,
                    );
                }
                report.writes += 1;
                report.written_windows.push(window_id);
                let result = apply_effect(
                    window_id,
                    WriteNote {
                        title,
                        kind: transition.kind,
                    },
                    effect,
                    writer,
                    diagnostics,
                    standins,
                    &mut report,
                );
                let accepted = result.is_ok();
                let status = match result {
                    Ok(()) => {
                        report.accepted_windows.push(window_id);
                        LayoutWindowStatus::Written(commit.reason)
                    }
                    Err(error) => LayoutWindowStatus::Rejected {
                        reason: LayoutWindowReason::WriteRefused,
                        error: error.to_string(),
                    },
                };
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status,
                });
                // The gate reads the remembered effect the preview saw: the
                // landing has not touched this window's record yet. A refused
                // write that would have un-parked the real window behind a
                // proxy leaves the parked record standing, so the proxy
                // survives into the next pass.
                let would_unpark_proxy =
                    memory.parks_real_window(window_id) && !effect.parks_real_window();
                if accepted || (policy.record_on_refuse && !would_unpark_proxy) {
                    memory.record_applied(window_id, effect);
                }
                if accepted && policy.record_live_frame {
                    memory.record_live_frame(window_id, effect.frame());
                }
            }
            Landing::SettleInPlace {
                needs_standin_settle,
                state_label,
            } => {
                if needs_standin_settle {
                    prepare_effect(window_id, effect, standins);
                    finish_effect(window_id, effect, standins);
                }
                skip_entry(
                    &mut report,
                    window_id,
                    transition,
                    LayoutWindowReason::AlreadyAtTarget,
                    false,
                    false,
                );
                if diagnostics.is_enabled(DiagnosticLevel::Debug) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window_id.0.to_string());
                    fields.insert("reason".into(), "already in place".into());
                    fields.insert("state".into(), state_label.into());
                    diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Debug,
                        "window left alone",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
            Landing::Skip(kind) => {
                let (reason, unreadable, clamped) = match kind {
                    SkipKind::AlreadyAtTarget => {
                        (LayoutWindowReason::AlreadyAtTarget, false, false)
                    }
                    SkipKind::WindowUnavailable { unreadable } => {
                        (LayoutWindowReason::WindowUnavailable, unreadable, false)
                    }
                    SkipKind::ApplicationClamped {
                        retry,
                        first_report,
                    } => {
                        if first_report {
                            report_clamped(
                                diagnostics,
                                window_id,
                                effect,
                                retry.live_frame,
                                retry.limits,
                                retry.streak,
                                &mut report,
                            );
                        }
                        (LayoutWindowReason::ApplicationClamped, false, true)
                    }
                };
                skip_entry(
                    &mut report,
                    window_id,
                    transition,
                    reason,
                    unreadable,
                    clamped,
                );
            }
        }
    }
    (report, begins)
}

/// Report one entry the pass did not write: the skip counter, the
/// unreadable/clamped extras, and the per-window result.
fn skip_entry(
    report: &mut LayoutPassReport,
    window_id: WindowId,
    transition: FrameTransition,
    reason: LayoutWindowReason,
    unreadable: bool,
    clamped: bool,
) {
    report.skipped += 1;
    if unreadable {
        report.unreadable_windows.push(window_id);
    }
    if clamped {
        report.clamped_windows.push(window_id);
    }
    report.window_results.push(LayoutWindowReport {
        window_id,
        transition,
        status: LayoutWindowStatus::Skipped(reason),
    });
}
