use super::*;

impl WindowReading for TestDesktop {
    /// The injected display refresh rate, read fresh on every call like the
    /// platform adapter's CoreGraphics mode read.
    fn display_refresh_rate_hz(
        &self,
        _display: &slat_platform_api::legacy::DisplayId,
    ) -> Option<f64> {
        self.0.borrow().display_refresh_rate_hz
    }

    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        self.0.borrow_mut().reads += 1;
        self.enumerate_windows(filter, display, false)
    }

    /// Models the WindowServer-only bounds inventory: it stays readable while
    /// the AX snapshot generation is invalidated. Bounds reflect the last write
    /// so an exit can verify what it placed the same way CoreGraphics would.
    fn window_rects(&self, display: Option<&DisplayId>) -> Result<Vec<Window>, ReadError> {
        self.0.borrow_mut().bounds_reads += 1;
        let readable = self.0.borrow().cg_inventory_readable;
        let frames = self.0.borrow().frames.clone();
        let mut windows = self.enumerate_windows(
            WindowFilterOptions::on_screen_any_window(),
            display,
            readable,
        )?;
        for window in &mut windows {
            if let Some(frame) = frames.get(&window.id).copied() {
                window.cg_bounds = Some(frame);
            }
        }
        Ok(windows)
    }

    fn off_space_window_facts(
        &self,
        pid: ProcessId,
        window_id: WindowId,
    ) -> Result<Option<slat_platform_api::legacy::OffSpaceWindowFacts>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.off_space_reads.push(window_id);
        if world.fail_off_space_for.contains(&window_id) {
            return Err(ReadError::Timeout(format!(
                "synthetic off-Space read for window #{}",
                window_id.0
            )));
        }
        let Some(mut facts) = world.off_space_facts.get(&(pid, window_id)).cloned() else {
            return Ok(None);
        };
        if let Some(limits) = world.limits.get(&window_id) {
            if facts.min_size.is_none()
                && let (Some(w), Some(h)) = (limits.min_width, limits.min_height)
            {
                facts.min_size = Some(slat_platform_api::legacy::Size::new(w, h));
            }
            if facts.max_size.is_none()
                && let (Some(w), Some(h)) = (limits.max_width, limits.max_height)
            {
                facts.max_size = Some(slat_platform_api::legacy::Size::new(w, h));
            }
        }
        Ok(Some(facts))
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.live_read_ids.push(window_id);
        if world.fail_live_until_snapshot_ensured {
            return Err(ReadError::Unavailable(
                "AX window snapshot was invalidated".into(),
            ));
        }
        if world.fail_live_window_for == Some(window_id) {
            return Err(ReadError::Unavailable(
                "synthetic live-window refusal".into(),
            ));
        }
        let frames = world.pinned_frames.as_ref().unwrap_or(&world.frames);
        Ok(world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned()
            .map(|mut live| {
                live.frame = frames.get(&window_id).copied();
                if world.ax_facts_missing.contains(&window_id) {
                    // The adapter read no AX element for this window. Every
                    // AX-derived field is a missing fact, not an application
                    // answer: no frame, and `is_movable == false` only because
                    // `facts.is_some_and(..)` saw `None`.
                    live.frame = None;
                    live.title = None;
                    live.subrole = None;
                    live.identifier = None;
                    live.has_titlebar = false;
                    live.is_movable = false;
                    live.is_resizable = false;
                    live.is_minimized = false;
                    live.is_full_screen = false;
                }
                live
            }))
    }

    /// The WindowServer's frame: every write updates `frames`, and a test can
    /// inject a frame that disagrees with what Accessibility reports.
    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        let world = self.0.borrow();
        if world.window_server_unreadable.contains(&window_id) {
            return None;
        }
        world
            .window_server_frames
            .get(&window_id)
            .copied()
            .or_else(|| world.frames.get(&window_id).copied())
    }

    /// The batch WindowServer read the liveness poll uses: one answer for the
    /// whole set, omitting the windows WindowServer no longer lists. Alive means
    /// the fake world still holds the window and no test marked it dead;
    /// `cg_inventory_readable` models the compositor refusing the read, which
    /// is a missing fact rather than evidence of death (Item #137 ticket 137b).
    fn window_server_windows(&self, window_ids: &[WindowId]) -> Result<Vec<Window>, ReadError> {
        let world = self.0.borrow();
        if !world.cg_inventory_readable {
            return Err(ReadError::Unavailable(
                "synthetic window liveness read".into(),
            ));
        }
        let mut windows = Vec::new();
        for window_id in window_ids {
            if world.window_server_dead.contains(window_id) {
                continue;
            }
            let Some(live) = world
                .windows
                .iter()
                .find(|live| live.id() == *window_id)
                .map(|live| live.window.clone())
            else {
                continue;
            };
            windows.push(Window {
                cg_bounds: world
                    .window_server_frames
                    .get(window_id)
                    .copied()
                    .or_else(|| world.frames.get(window_id).copied())
                    .or(live.cg_bounds),
                ..live
            });
        }
        Ok(windows)
    }

    /// The appeared-window fast path's read, modelled on the production
    /// adapter: it names one window, ignores the pinned snapshot generation,
    /// and judges geometry by the WindowServer's bounds when they exist.
    fn live_window_read_now(
        &self,
        window_id: WindowId,
    ) -> Result<Option<slat_platform_api::legacy::LiveWindowRead>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.live_read_ids.push(window_id);
        // Deliberately ignores `fail_live_until_snapshot_ensured`: that flag
        // models a generation-gated read, and this path's whole point is that
        // it does not go through the generation.
        if world.fail_live_window_for == Some(window_id) {
            return Err(ReadError::Unavailable(
                "synthetic live-window refusal".into(),
            ));
        }
        let Some(mut live) = world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned()
        else {
            return Ok(None);
        };
        // The snapshot generation this path exists to bypass is the `frames`
        // map *as pinned*, never the live one: pinning `pinned_frames` while a
        // generation is outstanding is what makes the ordinary read stale.
        let frame = world
            .window_server_frames
            .get(&window_id)
            .copied()
            .or_else(|| world.frames.get(&window_id).copied());
        live.frame = frame;
        let limits = world
            .limits
            .get(&window_id)
            .copied()
            .unwrap_or_else(WindowLimits::unconstrained);
        Ok(Some(slat_platform_api::legacy::LiveWindowRead {
            live,
            limits,
        }))
    }

    fn prepare_window_snapshot(&self) -> bool {
        let mut world = self.0.borrow_mut();
        world.snapshot_prepares += 1;
        !world.snapshot_pending
    }

    fn ensure_window_snapshot(&self) {
        let mut world = self.0.borrow_mut();
        world.snapshot_ensures += 1;
        // A waited-for generation publishes, so the next read is readable.
        world.fail_windows_until_snapshot_ensured = false;
        world.fail_live_until_snapshot_ensured = false;
        // The adapter pins the generation it waited for: every read until
        // `commit_window_snapshot` answers from the frames captured here.
        if world.pinned_frames.is_none() {
            world.pinned_frames = Some(world.frames.clone());
        }
    }

    fn commit_window_snapshot(&self) {
        let mut world = self.0.borrow_mut();
        world.snapshot_commits += 1;
        world.pinned_frames = None;
    }

    fn control_capabilities(
        &self,
        window_id: WindowId,
    ) -> Result<Option<StandInControlCapabilities>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.control_capability_reads += 1;
        Ok(world.control_capabilities.get(&window_id).copied())
    }

    fn control_state(
        &self,
        window_id: WindowId,
    ) -> Result<Option<slat_platform_api::legacy::WindowControlState>, ReadError> {
        let world = self.0.borrow();
        Ok(world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .map(|live| slat_platform_api::legacy::WindowControlState {
                is_minimized: live.is_minimized,
                is_full_screen: world
                    .control_state_fullscreen
                    .get(&window_id)
                    .copied()
                    .unwrap_or(live.is_full_screen),
            }))
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        let mut world = self.0.borrow_mut();
        world.limits_reads += 1;
        Ok(world
            .limits
            .get(&window_id)
            .copied()
            .unwrap_or(WindowLimits::unconstrained()))
    }

    fn window_limits_availability(&self) -> slat_platform_api::legacy::WindowLimitsAvailability {
        self.0.borrow().window_limits_availability
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        let world = self.0.borrow();
        if world.fail_focused_window {
            return Err(ReadError::Unavailable(
                "synthetic focused-window refusal".into(),
            ));
        }
        let Some(window_id) = world.focused_window else {
            return Ok(None);
        };
        let mut live = world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned();
        if let Some(live) = live.as_mut() {
            live.frame = world.frames.get(&window_id).copied();
        }
        Ok(live)
    }

    fn frontmost_application(
        &self,
    ) -> Result<Option<slat_platform_api::legacy::FrontmostApplication>, ReadError> {
        let world = self.0.borrow();
        if world.fail_frontmost_application {
            return Err(ReadError::Unavailable(
                "synthetic frontmost-application refusal".into(),
            ));
        }
        Ok(world.frontmost_application.clone())
    }

    /// The live read is a different source from the snapshot: a test sets
    /// `focused_now` to model macOS already naming the clicked window while
    /// the last snapshot generation still names the previous owner.
    fn focused_window_now(&self) -> Result<Option<LiveWindow>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.live_focus_reads += 1;
        if world.fail_focused_now {
            return Err(ReadError::Unavailable(
                "synthetic live focused-window refusal".into(),
            ));
        }
        // Only an explicitly modeled live source answers on its own; without
        // one the fake falls back to the snapshot fact, exactly like the
        // default port method.
        let live_source = world.focused_now;
        let Some(window_id) = live_source.or(world.focused_window) else {
            return Ok(None);
        };
        // Mirror the adapter contract: an authoritative live read replaces the
        // retained background fact, so the pending-snapshot fast path cannot
        // undo it.
        if live_source.is_some() {
            world.latest_focused = Some(window_id);
        }
        let mut live = world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned();
        if let Some(live) = live.as_mut() {
            live.frame = world.frames.get(&window_id).copied();
        }
        Ok(live)
    }

    fn latest_window_fact(
        &self,
        window_id: WindowId,
    ) -> Option<slat_platform_api::legacy::WindowFact> {
        self.0.borrow().latest_window_facts.get(&window_id).copied()
    }

    fn recent_window_snapshot(
        &self,
        window_id: WindowId,
    ) -> Option<slat_platform_api::legacy::RecentWindowSnapshot> {
        let world = self.0.borrow();
        let live = world.windows.iter().find(|live| live.id() == window_id)?;
        Some(slat_platform_api::legacy::RecentWindowSnapshot {
            pid: live.window.pid,
            app_name: live.window.app_name.clone(),
            title: live.title.clone(),
            frame: world.frames.get(&window_id).copied().or(live.frame),
            is_on_screen: live.window.is_on_screen,
            is_minimized: live.is_minimized,
            is_hidden: live.is_hidden,
            // The fake serves one synchronous world, so every fact it answers
            // with is as current as the read that produced it.
            facts_age: slat_platform_api::legacy::WindowFactAge::Current { generation: 0 },
        })
    }

    fn recent_focused_window(&self) -> Option<LiveWindow> {
        let world = self.0.borrow();
        let window_id = world.latest_focused?;
        world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned()
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(self
            .0
            .borrow()
            .hit_test_order
            .iter()
            .map(|window| window.id)
            .collect())
    }

    fn window_hit_test_order(&self) -> Result<Vec<Window>, ReadError> {
        let world = self.0.borrow();
        world
            .hit_test_order_reads
            .set(world.hit_test_order_reads.get() + 1);
        if world.fail_hit_test_order {
            return Err(ReadError::Unavailable(
                "synthetic window hit-test order".into(),
            ));
        }
        Ok(world.hit_test_order.clone())
    }
}

impl PointerReading for TestDesktop {
    fn pointer_location(&self) -> Result<Point, ReadError> {
        Ok(self.0.borrow().pointer)
    }
}

impl PointerWriting for TestDesktop {
    fn warp_pointer(&self, point: Point) -> Result<(), ReadError> {
        let mut world = self.0.borrow_mut();
        if world.reject_pointer_writes {
            return Err(ReadError::Unavailable("synthetic pointer refusal".into()));
        }
        world.pointer = point;
        Ok(())
    }
}

impl SpaceSwitching for TestDesktop {
    fn switch_space(
        &self,
        space: SpaceId,
        display: &DisplayId,
        mode: slat_platform_api::legacy::SpaceSwitchAnimation,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        let mut world = self.0.borrow_mut();
        world.space_switch_requests.push((space, display.clone()));
        world.space_switch_origins.push(origin);
        world.space_switch_modes.push(mode);
        world.space_switch_durations_ms.push(duration_ms);
        world
            .activation_order
            .push(format!("switch_space:{}", space.0));
        let outcome = world.switch_space_outcome;
        if matches!(
            outcome,
            SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop
        ) {
            if let Some(target) = world
                .displays
                .iter_mut()
                .find(|candidate| &candidate.id == display)
            {
                target.current_space = Some(space);
            }
            world.space = space;
        }
        outcome
    }
}

impl WindowSpaceMoving for TestDesktop {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome {
        let mut world = self.0.borrow_mut();
        world
            .window_move_requests
            .push((window_ids.to_vec(), space));
        let outcome = world.window_move_outcome;
        if matches!(
            outcome,
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate
        ) && world.fail_live_after_space_move
        {
            world.fail_live_until_snapshot_ensured = true;
        }
        if !matches!(
            outcome,
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate
        ) {
            return outcome;
        }
        let limit = world.move_window_limit.unwrap_or(window_ids.len());
        if let Some(memberships) = world.window_move_memberships.clone() {
            for window_id in window_ids {
                if let Some(spaces) = memberships.get(window_id) {
                    world.spaces.insert(*window_id, spaces.clone());
                }
            }
        } else {
            for window_id in window_ids.iter().take(limit) {
                world.spaces.insert(*window_id, vec![space]);
            }
        }
        outcome
    }
}

impl DisplayAndSpaceReading for TestDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        let world = self.0.borrow();
        world.displays_reads.set(world.displays_reads.get() + 1);
        if world.fail_displays {
            return Err(ReadError::Unavailable("synthetic display read".into()));
        }
        let remaining_failures = world.fail_displays_for_reads.get();
        if remaining_failures > 0 {
            world.fail_displays_for_reads.set(remaining_failures - 1);
            return Err(ReadError::Unavailable(
                "synthetic transient display read".into(),
            ));
        }
        if !world.displays.is_empty() {
            return Ok(world.displays.clone());
        }
        Ok(vec![DisplayInfo {
            id: DisplayId("test".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: world.space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(world.space),
            name: "Test".into(),
            is_active: true,
        }])
    }

    fn spaces(&self, _display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(Some(vec![self.0.borrow().space]))
    }

    fn current_space(&self, _display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(Some(self.0.borrow().space))
    }

    fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(Some(25.0))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        let world = self.0.borrow();
        if world.fail_active_space {
            return Err(ReadError::Unavailable("synthetic active Space read".into()));
        }
        Ok(Some(world.space))
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        let world = self.0.borrow();
        if world.fail_spaces_for == Some(window_id) {
            return Err(ReadError::Unavailable("synthetic Space read".into()));
        }
        Ok(world.spaces.get(&window_id).cloned())
    }
}
