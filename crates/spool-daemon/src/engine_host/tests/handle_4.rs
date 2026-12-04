/// Ticket 03 (ADR-0044 §6): the Split Handle drag owns zero-write semantics —
/// the gesture updates only ratios, the handle overlay and the Focus
/// Backdrop while live — and the MouseUp release commit lands the newest
/// tree through the ADR-0044 §1 dual path: a window the target still fits
/// inside direct-writes with animation intent, a window it does not fit
/// inside takes the AppKit-native park flight. Cancels write nothing.
/// The follow clock, the MouseDown covers and the take-over are retired.
pub(crate) mod split_handle_release_dual_path {
    use super::super::*;

    /// The world a release test needs: two managed windows on the scripted
    /// display, the root Split handle centre, the settled layout targets,
    /// and flight recording so the park path is attributable. `horizontal`
    /// reports whether the root Split lays its two leaves side by side
    /// (the ratio axis is x) or stacked (the axis is y).
    pub(crate) struct ReleaseWorld {
        pub(crate) host: EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
        pub(crate) writer: ScriptedWindowWriter,
        pub(crate) desktop: ScriptedDesktop,
        pub(crate) standins: super::super::native_anim_tracer::FlightRecordingStandIns,
        pub(crate) recording: RecordingEngineStandIns,
        pub(crate) diagnostics: RecordingDiagnostics,
        pub(crate) handle_centre: Point,
        pub(crate) horizontal: bool,
    }

    pub(crate) fn release_world() -> ReleaseWorld {
        let scenario = scripted_scenario(&[1, 2]);
        let writer = scenario.writer.clone();
        let desktop = scenario.desktop.clone();
        let diagnostics = scenario.diagnostics.clone();
        let recording = RecordingEngineStandIns::default();
        let standins =
            super::super::native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
        let mut host = host_with_scripted_config(
            scenario,
            pinned_transition_mechanism_config(),
            Box::new(standins.clone()),
        );
        host.start();
        host.spaces.set_focused_window(Some(WindowId(1)));
        let _ = host.scheduler.take_for_tick();
        writer.writes().borrow_mut().clear();

        let display = host.target_display().unwrap().visible_frame;
        let tree = current_view(&host.spaces).spine_tree().clone();
        let placement = spool_domain::split_handle_placements(&tree, display)
            .into_iter()
            .find(|placement| {
                tree.find_node(placement.split_id)
                    .is_some_and(|node| node.all_leaves().len() == 2)
            })
            .expect("the two-window tree has one root Split handle");
        let horizontal = placement.orientation == spool_domain::SplitOrientation::Horizontal;
        let handle_centre = Point::new(
            placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
            placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
        );
        ReleaseWorld {
            host,
            writer,
            desktop,
            standins,
            recording,
            diagnostics,
            handle_centre,
            horizontal,
        }
    }

    /// Every place write the release issues carries animation intent: the
    /// ADR-0044 §1 direct-write path leaves the enhanced-UI no-animation
    /// guard off so the application tweens the frame. An instant write here
    /// is the owner's hard jump — the interactive pass degrading
    /// `WriteAnimated` into a plain `Write`.
    fn assert_places_are_animated(places: &[&spool_testkit::ScriptedWrite], context: &str) {
        for place in places {
            let spool_testkit::ScriptedWriteKind::Layout(intent) = &place.kind else {
                panic!("{context}: a place is a layout write: {place:?}");
            };
            let spool_domain::WriteKind::Place { transition, .. } = intent.kind else {
                panic!("{context}: a place is a visible placement: {intent:?}");
            };
            assert_eq!(
                transition,
                spool_domain::TransitionKind::Animated,
                "{context}: the direct-write release must keep the system tween, \
                 not degrade to an instant hard jump: {place:?}"
            );
        }
    }

    impl ReleaseWorld {
        /// The point `offset` along the ratio axis from the handle centre.
        pub(crate) fn dragged(&self, offset: f64) -> Point {
            if self.horizontal {
                Point::new(self.handle_centre.x + offset, self.handle_centre.y)
            } else {
                Point::new(self.handle_centre.x, self.handle_centre.y + offset)
            }
        }

        /// MouseDown at the handle centre, then one drag tick by `offset`
        /// along the ratio axis: the gesture is live with the ratio moved.
        pub(crate) fn arm_and_drag(&mut self, offset: f64) {
            self.host.on_pointer_event(PointerEvent::MouseDown {
                modifiers: spool_domain::KeyModifiers::empty(),
                origin: PointerOrigin::Local,
                point: self.handle_centre,
            });
            let point = self.dragged(offset);
            self.host.on_pointer_event(PointerEvent::MouseDragged {
                origin: PointerOrigin::Local,
                point,
            });
        }

        pub(crate) fn mouse_up(&mut self, offset: f64) {
            self.host.on_pointer_event(PointerEvent::MouseUp {
                origin: PointerOrigin::Local,
                point: self.dragged(offset),
            });
        }

        pub(crate) fn ratio(&self) -> f64 {
            current_view(&self.host.spaces).slot_profile().ratio(0)
        }
    }

    /// MouseDown arms the gesture without a single write or present; drag
    /// ticks keep that invariant while the ratio follows the pointer.
    #[test]
    fn a_split_handle_drag_takes_no_windows_and_presents_nothing_until_release() {
        let mut world = release_world();
        let baseline_ratio = world.ratio();
        world.arm_and_drag(-40.0);

        assert!(
            world.host.split_handle_drag.is_active(),
            "the gesture armed at MouseDown"
        );
        assert!(
            world.writer.writes().borrow().is_empty(),
            "MouseDown writes nothing: {writes:?}",
            writes = world.writer.writes().borrow()
        );
        assert!(
            world.standins.inner.presentations.borrow().is_empty(),
            "MouseDown presents no cover: the follow clock is retired"
        );
        assert!(
            world.ratio() != baseline_ratio,
            "the drag moved the ratio: {} -> {}",
            baseline_ratio,
            world.ratio()
        );
    }

    /// The release commit routes each changed leaf through the ADR-0044 §1
    /// dual path: under the amended predicate (item #138) every release
    /// target holds its leaf's own limits — a slot-drag exchange or ratio
    /// change never parks — so both leaves direct-write once with the
    /// interactive writer's animation intent, in the same pass, and no
    /// stand-in presents (ADR-0044 §1, 2026-12-03 Amendment).
    #[test]
    fn a_split_handle_release_lands_the_dual_path_once() {
        let mut world = release_world();
        // Shrink the first leaf: the release reflows both leaves into the
        // dragged ratio (both targets hold their limits).
        world.arm_and_drag(-40.0);
        let writes_before_release = world.writer.writes().borrow().len();
        world.mouse_up(-40.0);

        let writes = world.writer.writes().borrow().clone();
        let release_writes = &writes[writes_before_release..];
        let places: Vec<_> = release_writes
            .iter()
            .filter(|write| write.kind.is_place())
            .collect();
        assert_eq!(
            places.len(),
            2,
            "both leaves direct-write exactly once: {release_writes:?}"
        );
        assert!(
            release_writes.iter().all(|write| !write.kind.is_park()),
            "a fitting release never parks: {release_writes:?}"
        );
        assert_places_are_animated(&places, "the ratio release");
        assert_eq!(
            world.recording.presentations.borrow().len(),
            0,
            "no stand-in covers a fitting release"
        );
        assert!(
            world
                .recording
                .transition_resize_parking_suppressed
                .borrow()
                .last()
                .cloned()
                .unwrap()
                .is_empty(),
            "the parking-linkage set stays empty without a parked window"
        );

        let new_targets = current_layout_targets(&world.host);
        for place in &places {
            assert_eq!(
                place.frame,
                Some(new_targets[&place.window_id]),
                "the release writes the dragged ratio's layout"
            );
        }
        assert!(
            world.host.presentation.is_idle(),
            "the direct-write release starts no flight"
        );
    }

    /// ADR-0044 §4: the release's animation-intent write arms the bounded
    /// compositor-check exemption. A settled pass inside the system tween (a
    /// space-switch tail, a rule reflow) must not judge the compositor's
    /// mid-flight frame and rewrite the window — that instant rewrite is the
    /// hard jump that cuts the tween the release just started.
    #[test]
    fn a_release_tween_is_exempt_from_the_following_settled_pass() {
        let mut world = release_world();
        world.arm_and_drag(-40.0);
        world.mouse_up(-40.0);
        let writes_after_release = world.writer.writes().borrow().len();
        let target = current_layout_targets(&world.host)[&WindowId(1)];
        // The application is mid-tween: the compositor shows neither endpoint.
        let mid_tween = Rect::new(
            target.origin.x - 20.0,
            target.origin.y,
            target.size.width,
            target.size.height,
        );
        world
            .desktop
            .state()
            .borrow_mut()
            .window_server_frames
            .insert(WindowId(1), mid_tween);
        let display = world.host.target_display().expect("a display");
        world
            .host
            .apply_layout_for(&display, spool_domain::PassOrigin::Background);

        assert_eq!(
            world.writer.writes().borrow().len(),
            writes_after_release,
            "the mid-tween compositor frame is exempt, not an instant rewrite: {writes:?}",
            writes = world.writer.writes().borrow()
        );
    }

    /// A Swap executed while the gesture was live defers its pass to zero
    /// writes (diagnosed, never silent) and the MouseUp release lands the
    /// swapped tree: under the amended predicate (item #138) both leaves'
    /// targets hold their own limits, so the release direct-writes both once
    /// with the interactive writer's animation intent — the owner's
    /// exchange, no stand-in, no park.
    #[test]
    fn a_release_landing_a_commanded_swap_direct_writes_both_leaves() {
        let mut world = release_world();
        world.arm_and_drag(-40.0);
        let writes_before_command = world.writer.writes().borrow().len();
        assert!(
            matches!(
                world
                    .host
                    .execute(EngineCommand::Swap(FocusDirection::Right)),
                EngineCommandResult::Swapped {
                    outcome: ContainerSwapOutcome::Swapped { .. }
                }
            ),
            "the command mutates the tree even while the gesture is live"
        );
        assert_eq!(
            world.writer.writes().borrow().len(),
            writes_before_command,
            "the command's layout pass defers: {writes:?}",
            writes = world.writer.writes().borrow()
        );
        assert!(
            world.diagnostics.events().borrow().iter().any(|event| {
                event.message == "layout pass deferred while the split handle drag is live"
            }),
            "the deferral is diagnosed"
        );
        assert!(
            world.recording.presentations.borrow().is_empty(),
            "the deferred pass presents nothing"
        );

        world.mouse_up(-40.0);
        let new_targets = current_layout_targets(&world.host);
        let writes = world.writer.writes().borrow().clone();
        let release_writes = &writes[writes_before_command..];
        let places: Vec<_> = release_writes
            .iter()
            .filter(|write| write.kind.is_place())
            .collect();
        assert_eq!(
            places.len(),
            2,
            "both swapped leaves direct-write once at the release: {release_writes:?}"
        );
        assert!(
            release_writes.iter().all(|write| !write.kind.is_park()),
            "an exchange never parks: {release_writes:?}"
        );
        assert_places_are_animated(&places, "the commanded swap's release");
        assert_eq!(
            world.recording.presentations.borrow().len(),
            0,
            "no cover presents on the direct-write release"
        );
        assert!(
            world
                .recording
                .transition_resize_parking_suppressed
                .borrow()
                .last()
                .cloned()
                .unwrap()
                .is_empty(),
            "the parking-linkage set stays empty"
        );

        for place in &places {
            assert_eq!(
                place.frame,
                Some(new_targets[&place.window_id]),
                "the release writes the swapped tree's layout"
            );
        }
        assert!(
            world.host.presentation.is_idle(),
            "the direct-write release starts no flight"
        );
    }

    /// Every cancel path — the Space left the visible set, a display change,
    /// application termination — ends the gesture with zero real-window
    /// writes and zero stand-in presents. ADR-0022 stands: the dragged ratio
    /// is not rolled back.
    #[test]
    fn a_canceled_split_handle_drag_writes_nothing_and_keeps_the_ratio() {
        let mut world = release_world();
        let baseline_ratio = world.ratio();
        world.arm_and_drag(-40.0);
        world
            .host
            .cancel_pointer_interactions_not_visible(&BTreeSet::new());

        assert!(
            world.writer.writes().borrow().is_empty(),
            "the cancel wrote nothing: {writes:?}",
            writes = world.writer.writes().borrow()
        );
        assert!(
            world.standins.inner.presentations.borrow().is_empty(),
            "the cancel presented no stand-in and withdrew none"
        );
        assert!(
            !world.host.split_handle_drag.is_active(),
            "the gesture ended with the cancel"
        );
        let ratio = world.ratio();
        assert!(
            ratio < baseline_ratio,
            "ADR-0022: a cancel does not roll the dragged ratio back:              {baseline_ratio} -> {ratio}"
        );
    }

    /// A MouseUp without a moved pointer finds no changed window: the
    /// release pass writes nothing and the gesture ends cleanly.
    #[test]
    fn a_zero_delta_split_handle_release_writes_nothing() {
        let mut world = release_world();
        world.host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: world.handle_centre,
        });
        world.mouse_up(0.0);
        assert!(
            world.writer.writes().borrow().is_empty(),
            "a zero-delta release writes nothing: {writes:?}",
            writes = world.writer.writes().borrow()
        );
        assert!(world.standins.inner.presentations.borrow().is_empty());
        assert!(
            !world.host.split_handle_drag.is_active(),
            "the gesture ended with the MouseUp"
        );
        assert!(
            world.host.presentation.is_idle(),
            "no animation began for an unchanged layout"
        );
    }
}
