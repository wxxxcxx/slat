use super::super::containment::evaluate_window_state_with_frame;
use super::super::effect::{LayoutEffect, classify_settle_write_axes, diff_fields};
use super::super::reconcile::{LayoutMemory, MismatchProgress, emit_window_error, in_place};
use super::super::report::LayoutWindowReason;
use super::super::transitions::FrameTransition;
use crate::{
    ContainerTree, DiagnosticsReporting, LayoutConfig, LogicalWindowId, Rect, WindowLimits,
    WindowReading, WriteAxes, ids::legacy_logical_to_surface,
};
use std::collections::HashMap;
use std::time::Instant;

/// What a settled pass decided to do with one leaf window, derived before any
/// write happens. Decision and execution are the two halves of the settled
/// path: the preview reads the live facts and produces this diff, the landing
/// executes it (#117 ticket 01). ADR-0006's effect-skip and `last_applied`
/// semantics are unchanged — the landing performs the same writes, in the
/// same order, the pre-split pass issued.
#[derive(Debug, Clone, PartialEq)]
pub enum SettledDiffAction {
    /// Write the target effect through the real-window writer: the settled
    /// diff's write sink.
    Write {
        title: Option<String>,
        reason: LayoutWindowReason,
        /// Present when the write retries a frame mismatch the memory has
        /// already counted: the landing reports the retry context first.
        mismatch_retry: Option<MismatchRetryContext>,
        /// The axes the write sends. Only a tween settle check narrows it
        /// (ADR-0044 Amendment 6): the compositor frame disagreed with the
        /// target on some axes, so only those are rewritten. Every other
        /// write is whole-frame.
        axes: WriteAxes,
    },
    /// The live frame already matches the target: no write this pass. The
    /// stand-in settle (prepare + finish) still runs while Layout Memory has
    /// not recorded this effect.
    SettleInPlace {
        needs_standin_settle: bool,
        state_label: &'static str,
    },
    /// No write, no presentation: the window was absent when its facts were
    /// read.
    Unavailable,
    /// No write, no presentation: the window's live facts could not be read.
    Unreadable,
    /// No write: the same target and the same readback have survived the
    /// bounded retry, so the application is clamping the write.
    Clamped {
        context: MismatchRetryContext,
        first_report: bool,
    },
}

/// The per-pass facts one stalled-write diagnostic reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MismatchRetryContext {
    pub streak: usize,
    pub live_frame: Option<Rect>,
    pub limits: Option<WindowLimits>,
}

/// One leaf window's outcome from a settled pass. Same diff form as
/// [`InteractivePreviewEntry`] — target effect, from→to transition, changed —
/// plus the settled-only action the freshly read live facts produced.
#[derive(Debug, Clone, PartialEq)]
pub struct SettledPreviewEntry {
    pub window_id: LogicalWindowId,
    pub effect: LayoutEffect,
    pub transition: FrameTransition,
    pub changed: bool,
    pub had_previous: bool,
    pub action: SettledDiffAction,
}

/// The settled path's diff: what one settled pass would do, decided in one
/// traversal before anything is written. The landing (`apply` module at the
/// layout root) is the write sink; a presentation sink consumes the same
/// entries (ADR-0041, ticket 02 onward).
#[derive(Debug, Clone, PartialEq)]
pub struct SettledPreview {
    pub layouts: HashMap<crate::NodeId, Rect>,
    pub entries: Vec<SettledPreviewEntry>,
    /// Fact-read diagnostics the preview already reported (unreadable live
    /// facts, unreadable size limits). The landing adds this to
    /// `report.errors` so the count stays one per emitted diagnostic.
    pub fact_read_errors: usize,
}

/// The effect a leaf with no readable facts projects: the same unconstrained
/// fallback evaluation the pass reports for it. A window whose facts cannot be
/// read has no readable `from`, so its transition starts from `None`.
fn unavailable_fallback_effect(
    container_rect: Rect,
    screen_bounds: Rect,
    config: &LayoutConfig,
) -> LayoutEffect {
    LayoutEffect::from_state(&evaluate_window_state_with_frame(
        WindowLimits::unconstrained(),
        None,
        container_rect,
        screen_bounds,
        config,
    ))
}

fn settled_entry(
    window_id: LogicalWindowId,
    from: Option<Rect>,
    effect: LayoutEffect,
    previous: Option<LayoutEffect>,
    action: SettledDiffAction,
) -> SettledPreviewEntry {
    let (transition, changed, had_previous) = diff_fields(from, effect, previous);
    SettledPreviewEntry {
        window_id,
        effect,
        transition,
        changed,
        had_previous,
        action,
    }
}

/// Compute what one settled pass would do, without doing any of it. Unlike
/// the interactive preview this traversal reads the window's live facts and
/// records them in Layout Memory — that read is the settled pass's job — but
/// it never writes a window and never touches a stand-in. The landing applies
/// the decided entries through `WindowWriting`; the presentation sink (ticket
/// 02 onward) feeds the same entries to the stand-in presenter.
pub fn preview_settled_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    desktop: &dyn WindowReading,
    diagnostics: &dyn DiagnosticsReporting,
    memory: &mut LayoutMemory,
    now: Instant,
) -> SettledPreview {
    let layouts = tree.compute_layout(screen_bounds);
    let mut entries = Vec::new();
    let mut fact_read_errors = 0usize;
    for (node_id, window_id) in tree.all_leaves() {
        let Some(container_rect) = layouts.get(&node_id).copied() else {
            continue;
        };
        let previous = memory.last_applied.get(&window_id).copied();
        let pending_landing = memory.pending_landing(window_id);

        let live = match desktop.live_window(legacy_logical_to_surface(window_id)) {
            Ok(Some(live)) => live,
            Ok(None) => {
                let effect =
                    unavailable_fallback_effect(container_rect, screen_bounds, &tree.config);
                entries.push(settled_entry(
                    window_id,
                    None,
                    effect,
                    previous,
                    SettledDiffAction::Unavailable,
                ));
                continue;
            }
            Err(error) => {
                emit_window_error(
                    diagnostics,
                    "window facts unreadable",
                    window_id,
                    error.to_string(),
                    None,
                );
                fact_read_errors += 1;
                let effect =
                    unavailable_fallback_effect(container_rect, screen_bounds, &tree.config);
                entries.push(settled_entry(
                    window_id,
                    None,
                    effect,
                    previous,
                    SettledDiffAction::Unreadable,
                ));
                continue;
            }
        };
        let (limits, diagnostic_limits) =
            match desktop.size_limits(legacy_logical_to_surface(window_id)) {
                Ok(limits) => {
                    memory.record_window_facts(window_id, limits, live.frame);
                    (limits, Some(limits))
                }
                Err(error) => {
                    emit_window_error(
                        diagnostics,
                        "window limits unreadable",
                        window_id,
                        error.to_string(),
                        live.title.as_deref(),
                    );
                    fact_read_errors += 1;
                    (WindowLimits::unconstrained(), None)
                }
            };
        let state = evaluate_window_state_with_frame(
            limits,
            live.frame,
            container_rect,
            screen_bounds,
            &tree.config,
        );
        let effect = LayoutEffect::from_state(&state);
        // ADR-0046 §3: while the Frame Animation owns a window, no settled
        // pass judges or rewrites its in-flight frame. The timeline's own end
        // check lands and verifies it; judging an intermediate frame here
        // would both misread it as a mismatch and snap the window to target.
        // The entry still carries the *newest* target, so a target that
        // arrived mid-flight is queued behind the current segment (the
        // ticket-03 retarget seam) instead of being lost.
        if memory.animation_guard_active(window_id, now) {
            entries.push(settled_entry(
                window_id,
                None,
                effect,
                previous,
                SettledDiffAction::SettleInPlace {
                    needs_standin_settle: false,
                    state_label: "frame animation owns the window",
                },
            ));
            continue;
        }
        let already_applied = previous == Some(effect);
        // A window this engine wrote and the snapshot already claims in place
        // is exactly the window whose write the application may have silently
        // refused: the AX snapshot echoes the requested frame the moment the
        // write is accepted, whether or not the window moved, so judging the
        // echo alone lets a refused write read back "settled" forever
        // (engineering rule 5; diag-131b: a Chrome window sat at its pre-write
        // frame for minutes while every pass skipped it). The WindowServer
        // frame is the compositor's truth, readable without an AX snapshot
        // generation, so a written window settles only when that frame agrees
        // too; a contradiction is judged by the compositor's frame and flows
        // into the bounded mismatch retry below with its visible diagnostics.
        // An unreadable compositor frame is a missing fact, not a refusal
        // (ADR-0032): the pass keeps judging by the snapshot, and a window
        // this engine did not write has no echo to distrust at all.
        let compositor_frame =
            if already_applied && memory.compositor_check_due(window_id, effect, now) {
                desktop.window_server_frame(legacy_logical_to_surface(window_id))
            } else {
                None
            };
        // A changed park/proxy effect is never "in place" even when its
        // offscreen origin agrees: the offscreen anchor is shared by every
        // size (the same corner), so origin equality says nothing about the
        // visible face — a container change moves the proxy_rect, and a
        // resident cover must route that change through the presentation
        // decide (ADR-0044 §1, 2026-12-04 Amendment) instead of teleporting
        // itself in `prepare_effect`. An unchanged effect settles exactly as
        // before.
        let changed_park = effect.parks_real_window() && !already_applied;
        // A compositor frame that disagreed with the target is the settle
        // check's evidence (ADR-0044 Amendment 6): the write that follows may
        // narrow to the axes it found off. Every other write — an unreadable
        // compositor frame (ADR-0032), or the snapshot's own disagreement —
        // stays whole-frame.
        let (in_place_now, readback, settle_axes) = match compositor_frame {
            Some(frame) if !in_place(effect, Some(frame)) => (
                false,
                Some(frame),
                classify_settle_write_axes(effect.frame(), frame),
            ),
            _ if changed_park => (false, live.frame, None),
            _ => (in_place(effect, live.frame), live.frame, None),
        };

        if in_place_now {
            memory.clear_mismatch(window_id);
            memory.clear_landing_attempt(window_id);
            memory.reaffirm_applied(window_id, effect);
            if compositor_frame.is_some() {
                memory.confirm_compositor(window_id, effect);
            }
            entries.push(settled_entry(
                window_id,
                readback,
                effect,
                previous,
                SettledDiffAction::SettleInPlace {
                    needs_standin_settle: !already_applied,
                    state_label: state.label(),
                },
            ));
            continue;
        }

        // A resident proxy's unconfirmed placement is judged exactly like a
        // write this engine already issued: the next readback either proves
        // the real window landed (the in-place branch above) or enters the
        // bounded mismatch retry. `last_applied` stays the proxy until then,
        // so the resident stand-in is never withdrawn for a clamped placement.
        let awaiting_proxy_landing = matches!(previous, Some(LayoutEffect::SnapshotProxy { .. }))
            && pending_landing == Some(effect)
            && matches!(effect, LayoutEffect::PlaceRealWindow(_));
        let (reason, mismatch_retry) = if already_applied || awaiting_proxy_landing {
            match memory.record_mismatch(window_id, effect, readback) {
                MismatchProgress::Retry { streak } => (
                    LayoutWindowReason::GeometryMismatch,
                    Some(MismatchRetryContext {
                        streak,
                        live_frame: readback,
                        limits: diagnostic_limits,
                    }),
                ),
                MismatchProgress::Clamped { streak, first } => {
                    entries.push(settled_entry(
                        window_id,
                        readback,
                        effect,
                        previous,
                        SettledDiffAction::Clamped {
                            context: MismatchRetryContext {
                                streak,
                                live_frame: readback,
                                limits: diagnostic_limits,
                            },
                            first_report: first,
                        },
                    ));
                    continue;
                }
            }
        } else {
            memory.clear_mismatch(window_id);
            let reason = if previous.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            };
            (reason, None)
        };

        entries.push(settled_entry(
            window_id,
            readback,
            effect,
            previous,
            SettledDiffAction::Write {
                title: live.title.clone(),
                reason,
                mismatch_retry,
                axes: settle_axes.unwrap_or(WriteAxes::Full),
            },
        ));
    }
    SettledPreview {
        layouts,
        entries,
        fact_read_errors,
    }
}
