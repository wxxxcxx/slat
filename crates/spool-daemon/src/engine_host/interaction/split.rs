//! Split Handle drag lifecycle and the Split Divider's hover verdict.
//!
//! `interaction/drag.rs` owns the pointer gestures (`begin_slot_drag_at`,
//! `update_pointer_drag`, `end_pointer_interaction`, the cursor chain). The
//! Split Handle gesture needs three of its own steps that read and write the
//! Split Divider hover presenter, so they live here where the gesture's whole
//! lifecycle is visible:
//!
//! - [`EngineHost::end_split_handle_drag`]: the release — ends the drag,
//!   re-judges the pointer through the one `OverlayReveal` seam (a release on
//!   the seam returns to `Hover`), lands the ADR-0044 §6 layout commit and
//!   persists a changed ratio profile.
//! - [`EngineHost::cancel_split_handle_drag`]: every cancellation path —
//!   resets the reveal context so the platform paints `Idle`, and re-delivers
//!   only when a verdict actually existed (a gesture that held none must not
//!   repaint handles a Maximize retracted).
//! - [`EngineHost::apply_split_handle_release_layout`]: the release commit
//!   pass, shared by both paths.

use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// The Split Handle release (ADR-0044 §6): the drag wrote nothing, so this
    /// is the first and only layout write of the episode, and it lands through
    /// the §1 dual path — windows whose new frame does not fit their current
    /// real frame park and fly, windows that fit direct-write with the system
    /// tween.
    pub(in crate::engine_host) fn end_split_handle_drag(&mut self, point: spool_domain::Point) {
        let placements = self.current_split_handle_placements();
        let valid = self
            .spaces
            .current_space()
            .is_some_and(|space| self.split_handle_drag.is_valid_for(space, &placements));
        if !valid {
            self.cancel_split_handle_drag();
            self.refresh_pointer_cursor_at(point);
            return;
        }
        let profile_changed = self.split_handle_profile_changed;
        self.split_handle_profile_changed = false;
        self.split_handle_drag.end();
        // The release ends the highlight before the release pass: the next
        // judgement drops the line back to Hover (pointer on the seam) or Idle.
        self.overlay_pointer_moved(point, Instant::now());
        self.present_backdrop();
        self.set_drag_producer(DragGateProducer::SplitHandle, false);
        self.refresh_pointer_cursor_at(point);
        let _report = self.apply_split_handle_release_layout();
        if profile_changed {
            self.persist_slot_profiles();
        }
    }

    /// Every Split Handle cancellation path: the divider must not keep the
    /// highlight or a stale hover, so the gesture ends, every verdict resets,
    /// and the handles re-deliver with `Idle` painted. A gesture that held no
    /// verdict (a press canceled before any hover) has nothing to retract, and
    /// re-delivering would repaint handles a Maximize just retracted.
    pub(in crate::engine_host) fn cancel_split_handle_drag(&mut self) {
        let profile_changed = self.split_handle_profile_changed;
        self.split_handle_profile_changed = false;
        let had_verdict = self.overlay_reveal.dividers_have_state();
        self.split_handle_drag.end();
        // One reset for both members and the Space binding (Q8): a cancel must
        // never leave a `Dragging`/`Hover` layer behind on either side.
        self.overlay_reveal.reset_context();
        // A cancel must not strand an `Idle` line under a pointer that still
        // rests on the seam: re-judge the pointer that actually is where it is.
        if let Some(space) = self.spaces.current_space() {
            if let Ok(point) = spool_domain::PointerReading::pointer_location(&self.desktop) {
                self.overlay_pointer_moved(point, Instant::now());
            }
            if had_verdict {
                let placements = self.current_split_handle_placements();
                self.present_split_handles_with_divider_state(space, &placements);
            }
        }
        self.present_backdrop();
        self.set_drag_producer(DragGateProducer::SplitHandle, false);
        self.interaction.set_cursor(PointerCursor::Arrow);
        if profile_changed {
            self.persist_slot_profiles();
        }
    }

    /// The Split Handle release commit pass (ADR-0044 §6): `PassOrigin::SplitHandleRelease`
    /// maps onto the §1 dual path.
    fn apply_split_handle_release_layout(&mut self) -> Option<LayoutPassReport> {
        let display = self.target_display()?;
        self.apply_interactive_layout_for(
            &display,
            spool_domain::PassOrigin::SplitHandleRelease,
            &BTreeSet::new(),
        )
    }
}
