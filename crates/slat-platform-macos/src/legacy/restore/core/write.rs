use super::super::diagnostics::{describe_rect, report_window_failure};
use super::super::geometry::frame_is_visible;
use super::RestoreCore;
use crate::legacy::{
    DiagnosticsReporting, LiveWindow, LogicalWindowId, Reach, ReadError, Rect, SpaceId,
    WindowWriteError, WriteAxes, WriteIntent, WriteKind, ids::legacy_logical_to_surface,
};
use std::thread;

impl<'a> RestoreCore<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::legacy::restore) fn place(
        &self,
        window_id: LogicalWindowId,
        target: Rect,
        screens: &[Rect],
        known_title: Option<&str>,
        spaces: &[SpaceId],
        on_visible_space: bool,
        diagnostics: &dyn DiagnosticsReporting,
    ) -> bool {
        let mut last_refusal: Option<WindowWriteError> = None;
        // Item #196: a restore of a parked/offscreen window is an Unpark so
        // the platform suppresses the application's own animation. A visible
        // window keeps the ordinary Place contract.
        let current_frame = self
            .desktop
            .window_server_frame(legacy_logical_to_surface(window_id))
            .or_else(|| {
                self.fresh_live_window(window_id)
                    .ok()
                    .flatten()
                    .and_then(|window| window.frame)
            });
        let unpark = current_frame.is_none_or(|frame| !frame_is_visible(frame, screens));
        for attempt in 0..self.attempts {
            if let Err(error) = self.write_frame(window_id, target, on_visible_space, unpark) {
                last_refusal = Some(error);
            }
            if self.window_landed(window_id, screens) {
                return true;
            }
            // Bounded IO readback wait between AX write attempts (ticket 04
            // classifies restore as a synchronous C-group IO wait; it is not a
            // self-scheduled timer).
            thread::sleep(self.settle);
            if self.window_landed(window_id, screens) {
                return true;
            }
            if attempt + 1 < self.attempts && self.window_disappeared(window_id) {
                break;
            }
        }

        if let Some(error) = last_refusal {
            report_window_failure(
                diagnostics,
                "window write refused",
                window_id,
                error.to_string(),
                known_title,
                spaces,
            );
        } else {
            let actual = self
                .desktop
                .window_server_frame(legacy_logical_to_surface(window_id))
                .or_else(|| {
                    self.fresh_live_window(window_id)
                        .ok()
                        .flatten()
                        .and_then(|window| window.frame)
                })
                .map(describe_rect)
                .unwrap_or_else(|| "unreadable".into());
            report_window_failure(
                diagnostics,
                "window did not come back on screen",
                window_id,
                format!("target {}, actual {}", describe_rect(target), actual),
                known_title,
                spaces,
            );
        }
        false
    }

    /// One frame write, choosing the locator for how the window is reachable.
    ///
    /// A window of a background Space is absent from `AXWindows`, so the
    /// ordinary locator is known to answer `WindowNotFound`; writing through
    /// the adapter's bounded off-Space locator is the only way to move it. A
    /// window of a visible Space that still cannot be enumerated (multi-window
    /// application, stale snapshot) gets the same fallback after the ordinary
    /// attempt, which is what makes "enumeration missed it" different from
    /// "the write failed".
    fn write_frame(
        &self,
        window_id: LogicalWindowId,
        target: Rect,
        on_visible_space: bool,
        unpark: bool,
    ) -> Result<(), WindowWriteError> {
        let surface = legacy_logical_to_surface(window_id);
        if unpark {
            return self.writer.write(surface, WriteIntent::unpark(target));
        }
        let place = |reach| WriteIntent {
            frame: target,
            kind: WriteKind::Place {
                reach,
                clamping: true,
                pid: None,
                interactive: false,
                axes: WriteAxes::Full,
            },
        };
        if !on_visible_space {
            return self.writer.write(surface, place(Reach::OffSpace));
        }
        match self.writer.write(surface, place(Reach::Visible)) {
            Err(WindowWriteError::WindowNotFound(_)) => {
                self.writer.write(surface, place(Reach::OffSpace))
            }
            other => other,
        }
    }

    /// Whether both locators agree the window is gone.
    ///
    /// `live_window` cannot describe a window of a background Space — exactly
    /// the case restore now handles — so its silence alone must not end the
    /// retries. The WindowServer frame answers for off-Space windows and is the
    /// authoritative absence.
    fn window_disappeared(&self, window_id: LogicalWindowId) -> bool {
        self.desktop
            .window_server_frame(legacy_logical_to_surface(window_id))
            .is_none()
            && self
                .desktop
                .live_window(legacy_logical_to_surface(window_id))
                .ok()
                .flatten()
                .is_none()
    }

    fn window_landed(&self, window_id: LogicalWindowId, screens: &[Rect]) -> bool {
        // The WindowServer's frame is the user-visible truth. It covers a
        // window in another Space that Accessibility cannot enumerate, and it
        // is readable while the AX snapshot generation is invalid. Only when
        // the adapter cannot answer does the application's AX frame stand in.
        if let Some(frame) = self
            .desktop
            .window_server_frame(legacy_logical_to_surface(window_id))
        {
            return frame_is_visible(frame, screens);
        }
        self.fresh_live_window(window_id)
            .ok()
            .flatten()
            .and_then(|window| window.frame)
            .is_some_and(|frame| frame_is_visible(frame, screens))
    }

    /// Waits for an un-invalidated generation for one inventory read and then
    /// releases it.
    ///
    /// Rescue and restore both write windows, and every write invalidates the
    /// shared snapshot. Holding a generation across those writes would make
    /// the inventory read see a world from before them.
    pub(in crate::legacy::restore) fn wait_for_snapshot(&self) {
        self.desktop.ensure_window_snapshot();
        self.desktop.commit_window_snapshot();
    }

    /// One live AX read for a window rescue or restore is about to write.
    ///
    /// The window writes preceding this read invalidate the shared snapshot,
    /// and [`WindowReading::ensure_window_snapshot`] answers the reads that
    /// follow from a pinned generation. A pin taken before the writes freezes
    /// every frame at its pre-write value: on the real shutdown path the
    /// windows did come back on screen, while this readback kept reporting the
    /// parked frame, so every restored window was counted and logged as
    /// unrestored. Waiting for a generation captured after the write and
    /// releasing the pin immediately keeps the readback truthful.
    ///
    /// This is the *application's* statement about the window. Landing is
    /// judged by [`WindowReading::window_server_frame`] instead, because AX can
    /// lag or disagree and cannot describe a window in another Space.
    pub(in crate::legacy::restore) fn fresh_live_window(
        &self,
        window_id: LogicalWindowId,
    ) -> Result<Option<LiveWindow>, ReadError> {
        self.desktop.ensure_window_snapshot();
        let live = self
            .desktop
            .live_window(legacy_logical_to_surface(window_id));
        self.desktop.commit_window_snapshot();
        live
    }

    /// The facts the restore decision stands on.
    /// The snapshot facts, completed by a direct read when the snapshot
    /// carried none — or `None` when the direct read cannot find the window.
    ///
    /// [`Self::restore_live_window`] falls back to the snapshot's shape when
    /// the direct read fails, because a parked window must still be attempted.
    /// A rescue that owes the window nothing takes the other branch: without
    /// facts it cannot tell a movable orphan from a window its application is
    /// keeping out of the way, so it does not move it.
    pub(in crate::legacy::restore) fn refresh_missing_accessibility_facts(
        &self,
        window_id: LogicalWindowId,
        snapshot: LiveWindow,
    ) -> Option<LiveWindow> {
        if snapshot.has_accessibility_facts() {
            return Some(snapshot);
        }
        match self
            .desktop
            .live_window_read_now(legacy_logical_to_surface(window_id))
        {
            Ok(Some(read)) => Some(read.live),
            Ok(None) => None,
            Err(_) => Some(snapshot),
        }
    }

    /// The facts the restore decision stands on.
    ///
    /// The shared snapshot carries Accessibility facts only for windows its
    /// generation enumerated, and `AXWindows` is scoped to the displayed
    /// Space's on-screen windows (ADR-0034). A parked, minimized or hidden
    /// window can therefore arrive with `facts: None`, and every AX field at
    /// its default — including `is_minimized == false`, `is_hidden == false`
    /// and `is_movable == false`. Those defaults are a failed read, not the
    /// application's answer (ADR-0032): reading them as facts both skipped
    /// parked windows silently and rewrote the frame of a minimized window.
    ///
    /// When the snapshot cannot describe the window, name it directly:
    /// [`WindowReading::live_window_read_now`] bypasses the snapshot
    /// generation and asks only this window's owner. A direct read that fails
    /// falls back to the snapshot's shape so the caller still attempts the
    /// write and counts a real failure instead of skipping the window.
    pub(super) fn restore_live_window(&self, window_id: LogicalWindowId) -> Option<LiveWindow> {
        let snapshot = self.fresh_live_window(window_id).ok().flatten();
        match snapshot {
            Some(window) if !window.has_accessibility_facts() => {
                match self
                    .desktop
                    .live_window_read_now(legacy_logical_to_surface(window_id))
                {
                    Ok(Some(read)) => Some(read.live),
                    Ok(None) => None,
                    Err(_) => Some(window),
                }
            }
            other => other,
        }
    }
}
