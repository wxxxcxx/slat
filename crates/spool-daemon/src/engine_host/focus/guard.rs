use super::*;

use crate::engine_host::FOCUS_READ_RETRY_LIMIT;

/// One pointer-Space episode of refused stand-in clicks for a window.
#[derive(Debug, Clone)]
pub(in crate::engine_host) struct PointerSpaceRefusal {
    /// The Visible Space under the pointer when the clicks happened.
    pub(in crate::engine_host) space: SpaceId,
    /// How many clicks this episode absorbed.
    pub(in crate::engine_host) count: u32,
    /// The most recent refusal reason, so the one aggregated line reports the
    /// last observed membership rather than the first.
    pub(in crate::engine_host) reason: String,
}

/// What an unreadable focus fact asks the caller to do.
#[derive(Debug, Default)]
pub(in crate::engine_host) struct FocusUnreadable {
    /// Report this reason once per episode: `Some` only when the reason
    /// differs from the one the episode already reported.
    pub(in crate::engine_host) report: Option<String>,
    /// Schedule one more bounded retry through the engine loop's gate.
    pub(in crate::engine_host) schedule_retry: bool,
}

/// The daemon's focus guard: the Focus Owner's display, the suppressed
/// system focus, and the per-episode memos that keep diagnostics and retries
/// bounded (one line per failure episode, one retry budget per episode, one
/// aggregated line per pointer-Space refusal episode).
#[derive(Debug, Default)]
pub(in crate::engine_host) struct FocusGuard {
    /// The display the Focus Owner lives on.
    pub(in crate::engine_host) focus_display_id: Option<DisplayId>,
    /// A system focus activation this daemon suppressed, with the pointer
    /// location at suppression time.
    pub(in crate::engine_host) suppressed_system_focus: Option<(WindowId, spool_domain::Point)>,
    /// The last `(focused_space, current_space)` pair whose AX focus was
    /// ignored because the focused Space is not visible.
    pub(in crate::engine_host) last_reported_invisible_focus: Option<(SpaceId, Option<SpaceId>)>,
    /// Pointer clicks the Space guard refused because the stand-in under the
    /// pointer belongs to another Space, folded into one episode per window
    /// and pointer Space.
    pub(in crate::engine_host) pointer_space_refusals: BTreeMap<WindowId, PointerSpaceRefusal>,
    /// How many extra reconciles the current unreadable-focus episode has
    /// scheduled. Reset by a readable fact.
    pub(in crate::engine_host) focus_read_retries: u8,
    /// The last unreadable-focus reason reported, so one failure episode
    /// emits one diagnostic instead of one per retry.
    pub(in crate::engine_host) last_reported_focus_failure: Option<String>,
}

impl FocusGuard {
    /// A readable focus fact ends the retry episode and re-arms its
    /// diagnostic.
    pub(in crate::engine_host) fn note_focus_fact_read(&mut self) {
        self.focus_read_retries = 0;
        self.last_reported_focus_failure = None;
    }

    /// The system focused window could not be read.
    ///
    /// The caller keeps the previous Focus Owner: an unreadable fact is not
    /// evidence that focus moved, and guessing would point the backdrop and
    /// Maximize at a window the user did not choose. The verdict stays
    /// bounded: report the failure once per episode (otherwise a stuck AX
    /// read is invisible in the diagnostics) and schedule at most
    /// [`FOCUS_READ_RETRY_LIMIT`] retries. Each retry waits for a fresh
    /// snapshot generation through the engine loop's existing gate, so this
    /// is not a timer and cannot spin on a dead read.
    pub(in crate::engine_host) fn note_focus_fact_unreadable(
        &mut self,
        error: &spool_domain::ReadError,
    ) -> FocusUnreadable {
        let reason = error.to_string();
        let mut outcome = FocusUnreadable::default();
        if self.last_reported_focus_failure.as_deref() != Some(reason.as_str()) {
            self.last_reported_focus_failure = Some(reason.clone());
            outcome.report = Some(reason);
        }
        if self.focus_read_retries < FOCUS_READ_RETRY_LIMIT {
            self.focus_read_retries += 1;
            outcome.schedule_retry = true;
        }
        outcome
    }

    /// Record a pointer click the Space guard refused because the stand-in
    /// under the pointer belongs to another Space.
    ///
    /// This is ordinary use: the pointer's Space shows a different set of
    /// windows, and the click landed on a rectangle a stand-in of another
    /// Space still covers. Spool deliberately does not switch Spaces for it,
    /// so the click is refused. One episode is one window in one pointer
    /// Space; repeated refusals are counted, and the caller writes the one
    /// aggregated `Notice` for the episode that just ended (the same window
    /// next refused in a different Space).
    pub(in crate::engine_host) fn note_pointer_space_refusal(
        &mut self,
        window_id: WindowId,
        space: SpaceId,
        reason: String,
    ) -> Option<(WindowId, PointerSpaceRefusal)> {
        let same_episode = self
            .pointer_space_refusals
            .get(&window_id)
            .is_some_and(|entry| entry.space == space);
        if same_episode {
            if let Some(entry) = self.pointer_space_refusals.get_mut(&window_id) {
                entry.count += 1;
                entry.reason = reason;
            }
            return None;
        }
        let ended = self.pointer_space_refusals.remove(&window_id);
        self.pointer_space_refusals.insert(
            window_id,
            PointerSpaceRefusal {
                space,
                count: 1,
                reason,
            },
        );
        ended.map(|previous| (window_id, previous))
    }

    /// End every open episode; the caller writes one aggregated line each.
    /// Called when the user's Space changes and when the host stops.
    pub(in crate::engine_host) fn drain_pointer_space_refusals(
        &mut self,
    ) -> Vec<(WindowId, PointerSpaceRefusal)> {
        std::mem::take(&mut self.pointer_space_refusals)
            .into_iter()
            .collect()
    }
}
