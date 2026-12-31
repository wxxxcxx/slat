use super::desktop::{SystemDesktop, select_standard_windows, snapshot_window_error};
use super::spaces::rects_intersect;
use crate::accessibility;
use crate::appkit;
use crate::cg;
use crate::skylight;
use slat_platform_api::legacy::{
    DisplayAndSpaceReading, DisplayId, FrontmostApplication, LiveWindow, OffSpaceWindowFacts,
    ProcessId, ReadError, Window, WindowFact, WindowFilterOptions, WindowId, WindowLimits,
    WindowLimitsAvailability, WindowReading, fill_missing_sizes,
};

impl WindowReading for SystemDesktop {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        if !accessibility::accessibility_granted() {
            return Err(ReadError::AccessibilityDenied);
        }
        let display_bounds = match display {
            Some(display_id) => self
                .displays()?
                .into_iter()
                .find(|display| &display.id == display_id)
                .map(|display| display.frame),
            None => None,
        };
        let own_process = ProcessId(std::process::id() as i32);
        let snapshot = self.snapshots.current()?;
        self.report_enumeration_gaps(&snapshot);
        let candidates = snapshot
            .windows
            .iter()
            .filter(|window| {
                display_bounds.is_none_or(|bounds| rects_intersect(bounds, window.cg_bounds))
                    && filter.allows_metadata(window, own_process)
            })
            .cloned()
            .collect::<Vec<_>>();

        // Restore's broad inventory must stay a cheap WindowServer scan.
        if !filter.standard_windows_only {
            return Ok(candidates);
        }
        select_standard_windows(&snapshot, candidates, filter, own_process)
    }

    /// A broad inventory is a WindowServer scan, so it must not depend on the
    /// shared AX snapshot generation. The window writes and Space events that
    /// precede an explicit pointer press routinely invalidate that generation,
    /// and a background capture can take longer than any wait a press may
    /// afford. Enumerating CoreGraphics directly keeps the grab: only identity
    /// and bounds facts are needed to decide which window sits in front of a
    /// Slot.
    ///
    /// The order of these records is part of the contract: Slot Drag reads the
    /// list as the occlusion order ("everything before a Slot's window covers
    /// it"). It must therefore come from [`cg::enumerate_on_screen`],
    /// the one CoreGraphics list kept in front-to-back stacking order. The
    /// `OptionAll` list also contains off-screen windows and does not keep its
    /// on-screen entries in stacking order, so filtering it by `is_on_screen`
    /// cannot recover the order. A read that genuinely needs off-screen
    /// records belongs to [`Self::window_bounds_inventory`], never this port.
    fn window_rects(&self, display: Option<&DisplayId>) -> Result<Vec<Window>, ReadError> {
        if !accessibility::accessibility_granted() {
            return Err(ReadError::AccessibilityDenied);
        }
        let display_bounds = match display {
            Some(display_id) => self
                .displays()?
                .into_iter()
                .find(|display| &display.id == display_id)
                .map(|display| display.frame),
            None => None,
        };
        let own_process = ProcessId(std::process::id() as i32);
        let filter = WindowFilterOptions::on_screen_any_window();
        Ok(cg::enumerate_on_screen()?
            .into_iter()
            .filter(|window| {
                display_bounds.is_none_or(|bounds| rects_intersect(bounds, window.cg_bounds))
                    && filter.allows_metadata(window, own_process)
            })
            .collect())
    }

    /// A pointer hit test asks which window owns a press, so this process's own
    /// windows belong in the answer: the stand-in under the pointer is one of
    /// them. CoreGraphics metadata needs neither Accessibility nor a snapshot
    /// generation. The enumeration must be `OptionOnScreenOnly`: that is the
    /// CoreGraphics list whose order is the WindowServer's own front to back
    /// stacking, which is what "topmost under the pointer" means. `OptionAll`
    /// is not in that order -- an on-screen window can precede one that is
    /// actually in front of it -- so filtering it by `is_on_screen` does not
    /// recover the order.
    fn window_hit_test_order(&self) -> Result<Vec<Window>, ReadError> {
        Ok(cg::enumerate_on_screen()?
            .into_iter()
            .filter(|window| window.is_on_screen)
            .collect())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let snapshot = self.snapshots.current()?;
        let Some(window) = snapshot.windows_by_id.get(&window_id).cloned() else {
            return Ok(None);
        };
        if let Some(error) = snapshot_window_error(&snapshot, window_id, window.pid) {
            return Err(error);
        }
        let facts = snapshot.facts_by_window.get(&window.id);
        let hidden = snapshot
            .hidden_by_pid
            .get(&window.pid)
            .copied()
            .unwrap_or(false);
        Ok(Some(accessibility::live_window(window, facts, hidden)))
    }

    /// The appeared-window fast path's read: identify the window from the
    /// WindowServer's own record, then read only that application's
    /// `AXWindow`.
    ///
    /// Deliberately independent of the shared snapshot generation. The
    /// `AXWindowCreated` notification that triggers this read invalidates that
    /// generation, and republishing it costs a whole-session `AXWindows`
    /// capture -- measured at 1.1-1.9s when one system XPC service stops
    /// answering. Waiting for it here would reproduce the very lag the fast
    /// path removes.
    ///
    /// The geometry the target is judged against is the WindowServer's bounds,
    /// not the Accessibility frame. Accessibility answers a write with the
    /// requested value before the compositor has committed it, so a frame read
    /// from it can claim a window is already in place while it is still
    /// visible where the application put it. ADR-0032 already sets this
    /// precedence for window size; the compositor is the truth for a decision
    /// whose whole purpose is to avoid a redundant or a missing write.
    fn live_window_read_now(
        &self,
        window_id: WindowId,
    ) -> Result<Option<slat_platform_api::legacy::LiveWindowRead>, ReadError> {
        let Some(window) =
            cg::window_record(window_id).map_err(|error| ReadError::Platform(error.to_string()))?
        else {
            return Ok(None);
        };
        let mut live = SystemDesktop::live_window_facts(self, &window)?;
        if let Some(bounds) = window.cg_bounds {
            live.frame = Some(bounds);
        }
        // Layout falls back to unconstrained limits for an unreadable limit
        // read, so the fast path must compute the same target instead of
        // refusing to run.
        let limits = SystemDesktop::live_window_limits(self, &window)
            .unwrap_or_else(|_| WindowLimits::unconstrained());
        Ok(Some(slat_platform_api::legacy::LiveWindowRead {
            live,
            limits,
        }))
    }

    fn latest_window_fact(&self, window_id: WindowId) -> Option<WindowFact> {
        self.snapshots
            .recent_window_fact(window_id)
            .map(|fact| WindowFact {
                frame: fact.frame,
                is_full_screen: fact.is_full_screen,
            })
    }

    fn recent_window_snapshot(
        &self,
        window_id: WindowId,
    ) -> Option<slat_platform_api::legacy::RecentWindowSnapshot> {
        self.snapshots.recent_window_snapshot(window_id)
    }

    fn recent_focused_window(&self) -> Option<LiveWindow> {
        self.snapshots.recent_focused_window().map(|focused| {
            accessibility::live_window(focused.window, Some(&focused.facts), focused.hidden)
        })
    }

    fn live_windows(
        &self,
        window_ids: &[WindowId],
    ) -> Vec<(WindowId, Result<Option<LiveWindow>, ReadError>)> {
        if !accessibility::accessibility_granted() {
            return window_ids
                .iter()
                .map(|window_id| (*window_id, Err(ReadError::AccessibilityDenied)))
                .collect();
        }
        let snapshot = match self.snapshots.current() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return window_ids
                    .iter()
                    .map(|window_id| (*window_id, Err(error.clone())))
                    .collect();
            }
        };
        self.report_enumeration_gaps(&snapshot);
        window_ids
            .iter()
            .map(|window_id| {
                let Some(window) = snapshot.windows_by_id.get(window_id).cloned() else {
                    return (*window_id, Ok(None));
                };
                if let Some(error) = snapshot_window_error(&snapshot, *window_id, window.pid) {
                    return (*window_id, Err(error));
                }
                let facts = snapshot.facts_by_window.get(window_id);
                let hidden = snapshot
                    .hidden_by_pid
                    .get(&window.pid)
                    .copied()
                    .unwrap_or(false);
                let result = Ok(Some(accessibility::live_window(window, facts, hidden)));
                (*window_id, result)
            })
            .collect()
    }

    fn prepare_window_snapshot(&self) -> bool {
        self.snapshots.prepare()
    }

    fn ensure_window_snapshot(&self) {
        self.snapshots.ensure_ready();
    }

    /// The compositor's frame, read straight from CoreGraphics. Deliberately
    /// independent of the AX snapshot generation: restore needs this right
    /// after a write, when that generation is invalid, and it needs it for a
    /// window in another Space that AX cannot enumerate.
    fn window_server_frame(&self, window_id: WindowId) -> Option<slat_platform_api::legacy::Rect> {
        cg::window_description(window_id)
            .ok()
            .flatten()
            .and_then(|window| window.cg_bounds)
    }

    /// A direct CoreGraphics read of the display's current mode, never a
    /// retained fact: the animation that asks is about to write frames, and a
    /// mode change must be visible now. `None` covers both "no such display"
    /// and "the mode reports an impossible rate" (`0`, negative, absurdly
    /// large), which the caller handles by falling back to the loop rate.
    fn display_refresh_rate_hz(&self, display: &DisplayId) -> Option<f64> {
        cg::display_refresh_rate_hz(display)
    }

    /// One WindowServer round trip for the whole batch, independent of the AX
    /// snapshot generation like [`Self::window_server_frame`].
    fn window_server_windows(
        &self,
        window_ids: &[WindowId],
    ) -> Result<Vec<slat_platform_api::legacy::Window>, ReadError> {
        cg::window_descriptions(window_ids)
    }

    fn commit_window_snapshot(&self) {
        self.snapshots.commit();
    }

    /// A synchronous AX read, called only from the reconcile boundary. The
    /// WindowServer record supplies the owning process without waiting for a
    /// fresh AX snapshot generation.
    fn control_capabilities(
        &self,
        window_id: WindowId,
    ) -> Result<Option<slat_platform_api::legacy::StandInControlCapabilities>, ReadError> {
        let Some(pid) = cg::window_description(window_id)
            .map_err(|error| ReadError::Platform(error.to_string()))?
            .map(|window| window.pid)
        else {
            return Ok(None);
        };
        accessibility::control_capabilities(pid, window_id)
    }

    fn control_state(
        &self,
        window_id: WindowId,
    ) -> Result<Option<slat_platform_api::legacy::WindowControlState>, ReadError> {
        let Some(pid) = cg::window_by_id(window_id)
            .map_err(|error| ReadError::Platform(error.to_string()))?
            .map(|window| window.pid)
        else {
            return Ok(None);
        };
        accessibility::control_state(pid, window_id)
    }

    /// The size-limit source is a property of the AX attribute set, not of a
    /// snapshot, so it answers even before the first window is read. The
    /// answer starts `Unknown` and becomes `WindowServerOnly` once the first
    /// per-process probe has seen `kAXErrorAttributeUnsupported`.
    fn window_limits_availability(&self) -> WindowLimitsAvailability {
        accessibility::window_limits_availability()
    }

    fn off_space_window_facts(
        &self,
        pid: ProcessId,
        window_id: WindowId,
    ) -> Result<Option<OffSpaceWindowFacts>, ReadError> {
        let mut facts = match accessibility::read_off_space_window_facts(pid, window_id)? {
            Some(facts) => facts,
            None => return Ok(None),
        };
        if (facts.min_size.is_none() || facts.max_size.is_none())
            && let Ok(limits) = skylight::constraints(window_id)
        {
            fill_missing_sizes(&mut facts.min_size, &mut facts.max_size, limits);
        }
        Ok(Some(facts))
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        let limits = (|| {
            let snapshot = self.snapshots.current()?;
            let Some(window) = snapshot.windows_by_id.get(&window_id) else {
                return Err(ReadError::Platform(format!(
                    "window #{} no longer exists",
                    window_id.0
                )));
            };
            if let Some(error) = snapshot_window_error(&snapshot, window_id, window.pid) {
                return Err(error);
            }
            let facts = snapshot
                .facts_by_window
                .get(&window_id)
                .cloned()
                .unwrap_or_default();
            match skylight::constraints(window_id) {
                Ok(mut limits) => {
                    accessibility::apply_attribute_limits(&mut limits, &facts);
                    Ok(limits)
                }
                Err(error) => {
                    let mut limits = WindowLimits::unknown();
                    accessibility::apply_attribute_limits(&mut limits, &facts);
                    if !limits.any_known() {
                        Err(error)
                    } else {
                        Ok(limits)
                    }
                }
            }
        })()?;
        Ok(crate::learned_constraints::apply(window_id, limits))
    }

    /// Answers from the shared snapshot's per-pid generation.
    ///
    /// A pid the readable generation does not describe has no established
    /// fact, so this answers `Err`; only the application's own answer is
    /// `Ok(None)`.
    fn application_bundle_id(&self, pid: ProcessId) -> Result<Option<String>, ReadError> {
        let snapshot = self.snapshots.current()?;
        snapshot
            .bundle_ids_by_pid
            .get(&pid)
            .cloned()
            .unwrap_or_else(|| {
                Err(ReadError::Unavailable(format!(
                    "no application fact for pid {}",
                    pid.0
                )))
            })
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        let snapshot = self.snapshots.current()?;
        let Some(focused) = snapshot.focused.clone()? else {
            return Ok(None);
        };
        let mut window = snapshot
            .windows_by_id
            .get(&focused.window_id)
            .cloned()
            .unwrap_or(Window {
                id: focused.window_id,
                pid: focused.pid,
                app_name: None,
                layer: slat_platform_api::legacy::WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: None,
            });
        window.pid = focused.pid;
        let hidden = snapshot
            .hidden_by_pid
            .get(&focused.pid)
            .copied()
            .unwrap_or(false);
        Ok(Some(accessibility::live_window(
            window,
            Some(&focused.facts),
            hidden,
        )))
    }

    /// The event-time focus fact bypasses the cached snapshot generation:
    /// `ApplicationActivated` arrives before the full inventory that carries
    /// `focused` is re-captured, so the two cheap AX reads are made directly.
    ///
    /// The read is written through to the retained background fact. The engine
    /// loop's pending-snapshot path reads that fact every tick; leaving it at
    /// the previous application would make the slow path undo this answer.
    fn frontmost_application(&self) -> Result<Option<FrontmostApplication>, ReadError> {
        Ok(appkit::frontmost_application())
    }

    fn focused_window_now(&self) -> Result<Option<LiveWindow>, ReadError> {
        // Reserve the sequence before the AX read: the notification reader
        // shares the retained fact, so the read that started later owns it.
        let seq = self.snapshots.reserve_focus_read_seq();
        let focused = accessibility::focused_live_window()?;
        self.snapshots.note_live_focused(seq, focused.as_ref());
        Ok(focused)
    }

    fn window_ids_at(
        &self,
        point: slat_platform_api::legacy::Point,
    ) -> Result<Vec<WindowId>, ReadError> {
        let snapshot = self.snapshots.current()?;
        Ok(snapshot
            .windows
            .iter()
            .filter(|window| {
                window
                    .cg_bounds
                    .is_some_and(|bounds| slat_platform_api::legacy::contains_point(bounds, point))
            })
            .map(|window| window.id)
            .collect())
    }
}
