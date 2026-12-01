use super::*;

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
        pub(crate) standins: super::super::native_anim_tracer::FlightRecordingStandIns,
        pub(crate) recording: RecordingEngineStandIns,
        pub(crate) diagnostics: RecordingDiagnostics,
        pub(crate) handle_centre: Point,
        pub(crate) targets: BTreeMap<WindowId, Rect>,
        pub(crate) horizontal: bool,
    }

    pub(crate) fn release_world() -> ReleaseWorld {
        let scenario = scripted_scenario(&[1, 2]);
        let writer = scenario.writer.clone();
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
        host.engine.set_focused_window(Some(WindowId(1)));
        let _ = host.scheduler.take_for_tick();
        writer.writes().borrow_mut().clear();

        let display = host.target_display().unwrap().visible_frame;
        let tree = current_view(&host.engine).spine_tree().clone();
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
        let targets = current_layout_targets(&host);
        ReleaseWorld {
            host,
            writer,
            standins,
            recording,
            diagnostics,
            handle_centre,
            targets,
            horizontal,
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

        /// The leaf that a negative drag shrinks: the one whose target
        /// starts earlier along the ratio axis.
        pub(crate) fn first_leaf(&self) -> WindowId {
            let axis = |frame: &Rect| {
                if self.horizontal {
                    frame.origin.x
                } else {
                    frame.origin.y
                }
            };
            *self
                .targets
                .iter()
                .min_by(|a, b| {
                    axis(a.1)
                        .partial_cmp(&axis(b.1))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap()
                .0
        }

        /// The leaf that a negative drag grows.
        pub(crate) fn second_leaf(&self) -> WindowId {
            let other = self.first_leaf();
            if other == WindowId(1) {
                WindowId(2)
            } else {
                WindowId(1)
            }
        }

        pub(crate) fn ratio(&self) -> f64 {
            current_view(&self.host.engine).slot_profile().ratio(0)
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
    /// dual path in one pass: the leaf whose new frame still fits beside its
    /// neighbour's pre-release frame direct-writes once, the leaf that grows
    /// into the neighbour's old frame takes the AppKit-native park flight
    /// and lands through the two-leg landing, and only the flying leaf arms
    /// the parking-linkage suppression set (ADR-0044 §4).
    #[test]
    fn a_split_handle_release_lands_the_dual_path_once() {
        let mut world = release_world();
        let first = world.first_leaf();
        let second = world.second_leaf();
        let display = world.host.target_display().unwrap();
        // Shrink the first leaf: its new frame stays clear of its
        // neighbour's pre-release frame (direct write) while the second
        // leaf grows into it (park flight).
        world.arm_and_drag(-40.0);
        let writes_before_release = world.writer.writes().borrow().len();
        world.mouse_up(-40.0);

        let writes = world.writer.writes().borrow().clone();
        let release_writes = &writes[writes_before_release..];
        let first_places: Vec<_> = release_writes
            .iter()
            .filter(|write| {
                write.window_id == first && write.kind == spool_testkit::ScriptedWriteKind::Place
            })
            .collect();
        assert_eq!(
            first_places.len(),
            1,
            "the fitting leaf direct-writes exactly once: {release_writes:?}"
        );
        let new_targets = current_layout_targets(&world.host);
        assert_eq!(first_places[0].frame, Some(new_targets[&first]));
        let second_parks: Vec<_> = release_writes
            .iter()
            .filter(|write| {
                write.window_id == second && write.kind == spool_testkit::ScriptedWriteKind::Park
            })
            .collect();
        assert_eq!(
            second_parks.len(),
            1,
            "the growing leaf parks exactly once at the release: {release_writes:?}"
        );
        assert_eq!(
            second_parks[0].frame,
            Some(spool_domain::calculate_offscreen_rect(
                world.targets[&second].size,
                display.visible_frame,
                world.host.engine.offscreen_corner(),
            )),
            "the park resizes the real window at the offscreen anchor"
        );
        let flights = world.standins.flights().clone();
        assert_eq!(
            flights.len(),
            1,
            "one AppKit flight, for the growing leaf only: {flights:?}"
        );
        assert_eq!(flights[0].0, second, "the flight carries the growing leaf");
        assert_eq!(
            flights[0].1, new_targets[&second],
            "the flight targets the released tree's frame"
        );
        assert_eq!(
            world.recording.presentations.borrow().len(),
            1,
            "one cover presents once at the release begin"
        );
        assert_eq!(
            world
                .recording
                .transition_resize_parking_suppressed
                .borrow()
                .last()
                .cloned()
                .unwrap(),
            BTreeSet::from([second]),
            "only the flying leaf arms the parking-linkage set"
        );

        // The two-leg landing: one write burst per loop boundary, then the
        // covers leave and the suppression set clears with the flight.
        world.standins.complete(&[second]);
        world.host.drain_transition_completions();
        world.host.drain_transition_completions();
        assert!(
            world.host.presentation.is_idle(),
            "the release animation landed"
        );
        let writes = world.writer.writes().borrow().clone();
        let second_places: Vec<_> = writes
            .iter()
            .filter(|write| {
                write.window_id == second && write.kind == spool_testkit::ScriptedWriteKind::Place
            })
            .collect();
        assert_eq!(
            second_places.len(),
            1,
            "the landing writes the target exactly once: {writes:?}"
        );
        assert_eq!(second_places[0].frame, Some(new_targets[&second]));
        assert!(
            world.recording.presented_windows().is_empty(),
            "the cover leaves after its landing"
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
            "the flight is over: the parking-linkage set clears"
        );
    }

    /// The park path from a command's overlap: a Swap executed while the
    /// gesture was live defers its pass to zero writes (diagnosed, never
    /// silent) and the MouseUp release lands the swapped tree — both leaves'
    /// targets intersect the other's pre-release frame, so both take the
    /// AppKit-native park flight with the two-leg landing.
    #[test]
    fn a_release_landing_a_commanded_swap_takes_the_park_path() {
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
        let parks: Vec<_> = release_writes
            .iter()
            .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Park)
            .collect();
        assert_eq!(
            parks.len(),
            2,
            "both swapped leaves park once at the release: {release_writes:?}"
        );
        let flights = world.standins.flights().clone();
        assert_eq!(
            flights.len(),
            2,
            "both swapped leaves fly the park path: {flights:?}"
        );
        for (window_id, rect, _) in &flights {
            assert_eq!(
                rect, &new_targets[window_id],
                "each flight targets the released tree's frame"
            );
        }
        assert_eq!(
            world.recording.presentations.borrow().len(),
            2,
            "one cover per flying leaf, presented once at the release begin"
        );
        assert_eq!(
            world
                .recording
                .transition_resize_parking_suppressed
                .borrow()
                .last()
                .cloned()
                .unwrap(),
            BTreeSet::from([WindowId(1), WindowId(2)]),
            "both flying leaves arm the parking-linkage set"
        );

        // The two-leg landing: one write burst per loop boundary, then the
        // covers leave and the suppression set clears with the flights.
        world.standins.complete(&[WindowId(1), WindowId(2)]);
        world.host.drain_transition_completions();
        world.host.drain_transition_completions();
        assert!(
            world.host.presentation.is_idle(),
            "the release animation landed"
        );
        let writes = world.writer.writes().borrow().clone();
        let places: Vec<_> = writes
            .iter()
            .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
            .collect();
        assert_eq!(
            places.len(),
            2,
            "the landing writes each swapped leaf once: {writes:?}"
        );
        for place in &places {
            assert_eq!(place.frame, Some(new_targets[&place.window_id]));
        }
        assert!(
            world.recording.presented_windows().is_empty(),
            "the covers leave after their landings"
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
            "the flights are over: the parking-linkage set clears"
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
