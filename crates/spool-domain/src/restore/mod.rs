//! Rescue and graceful-restore policy shared by the daemon and system probe.

mod core;
mod diagnostics;
mod geometry;
mod parallel;
mod service;
mod types;

pub use geometry::{centered, frame_is_visible, is_offscreen, reanchored_park_frame};
pub use parallel::ParallelRestoreService;
pub use service::RestoreService;
pub use types::{
    RESCUE_SIZE, RESTORE_ATTEMPTS, RESTORE_DEADLINE, RESTORE_ENUMERATION_ATTEMPTS,
    RESTORE_MAX_PARALLEL_APPS, RESTORE_SETTLE, RESTORE_SIZE, RescueOutcome, RescueSummary,
    RestoreGroup, group_windows_by_pid,
};

#[cfg(test)]
mod tests {
    use super::{RescueOutcome, RescueSummary, centered, is_offscreen};
    use crate::{
        DisplayId, DisplayInfo, OffscreenCorner, Rect, Size, SpaceId, SpaceInfo, SpaceType,
    };

    #[test]
    fn rescue_summary_never_reports_complete_when_a_write_was_refused() {
        let outcome = RescueOutcome::new(4, 4, 4, 3);
        let summary = RescueSummary::describe(outcome);
        assert!(summary.is_failure);
        assert!(summary.message.contains("moved 3 of 4"));
        assert!(!summary.message.contains("Rescued all"));
    }

    #[test]
    fn unreadable_windows_are_not_reported_as_nothing_to_rescue() {
        let summary = RescueSummary::describe(RescueOutcome::new(3, 0, 0, 0));
        assert!(summary.is_failure);
        assert!(summary.message.contains("could not verify any window"));
        assert!(!summary.message.contains("Nothing to rescue"));
    }

    #[test]
    fn clean_and_empty_rescues_have_distinct_success_text() {
        assert!(
            RescueSummary::describe(RescueOutcome::new(4, 4, 4, 4))
                .message
                .contains("Moved 4")
        );
        assert!(!RescueSummary::describe(RescueOutcome::new(4, 4, 4, 4)).is_failure);
        let empty = RescueSummary::describe(RescueOutcome::new(2, 2, 0, 0));
        assert_eq!(
            empty.message,
            "Nothing to rescue: no window was parked offscreen."
        );
        assert!(!empty.is_failure);
    }

    #[test]
    fn visibility_requires_every_edge_to_fit_inside_one_display() {
        let screens = [
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            Rect::new(1000.0, 0.0, 1000.0, 800.0),
        ];
        assert!(is_offscreen(
            Rect::new(2200.0, 50.0, 500.0, 400.0),
            &screens
        ));
        assert!(!is_offscreen(
            Rect::new(1050.0, 50.0, 500.0, 400.0),
            &screens
        ));
    }

    #[test]
    fn rescue_and_restore_use_their_historical_centered_sizes() {
        let screen = Rect::new(100.0, 50.0, 1000.0, 800.0);
        assert_eq!(
            centered(Size::new(600.0, 400.0), screen),
            Rect::new(300.0, 250.0, 600.0, 400.0)
        );
    }

    use super::reanchored_park_frame;
    use crate::layout::calculate_offscreen_rect;

    fn display(id: &str, frame: Rect, current: Option<SpaceId>, active: bool) -> DisplayInfo {
        DisplayInfo {
            id: DisplayId(id.into()),
            frame,
            visible_frame: frame,
            menu_bar_height: 0.0,
            spaces: current.map(|space| {
                vec![SpaceInfo {
                    id: space,
                    kind: SpaceType::UserDesktop,
                }]
            }),
            current_space: current,
            name: id.into(),
            is_active: active,
        }
    }

    fn two_displays() -> Vec<DisplayInfo> {
        vec![
            display(
                "main",
                Rect::new(0.0, 0.0, 1000.0, 800.0),
                Some(SpaceId(7)),
                true,
            ),
            display(
                "second",
                Rect::new(1000.0, 0.0, 1200.0, 900.0),
                Some(SpaceId(9)),
                false,
            ),
        ]
    }

    #[test]
    fn a_parked_frame_on_a_vanished_display_moves_to_the_owner_display_edge() {
        let before = two_displays();
        let parked = calculate_offscreen_rect(
            Size::new(640.0, 480.0),
            before[1].visible_frame,
            OffscreenCorner::BottomRight,
        );
        // Space 9 belongs to the display that appeared, so it is still listed;
        // the frame has to stay on that display's edge.
        let still_two =
            reanchored_park_frame(parked, &before, &[SpaceId(9)], OffscreenCorner::BottomRight);
        assert_eq!(still_two, None, "no topology change, no write");

        // After the unplug only the main display remains. The window's Space 9
        // has no owner any more, so the active display anchors it.
        let after = vec![before[0].clone()];
        let reanchored =
            reanchored_park_frame(parked, &after, &[SpaceId(9)], OffscreenCorner::BottomRight)
                .expect("a parked frame outside every remaining display must be re-anchored");
        assert_eq!(
            reanchored,
            calculate_offscreen_rect(
                Size::new(640.0, 480.0),
                after[0].visible_frame,
                OffscreenCorner::BottomRight
            )
        );
        assert!(
            is_offscreen(reanchored, &[after[0].visible_frame]),
            "the new park frame is outside the remaining display, not inside it"
        );
        assert_eq!(
            reanchored.size, parked.size,
            "re-anchoring keeps the parked size so the restore target is preserved"
        );
    }

    #[test]
    fn a_parked_frame_still_outside_a_current_display_is_left_alone() {
        let displays = two_displays();
        let parked = calculate_offscreen_rect(
            Size::new(400.0, 300.0),
            displays[1].visible_frame,
            OffscreenCorner::BottomRight,
        );
        assert_eq!(
            reanchored_park_frame(
                parked,
                &displays,
                &[SpaceId(9)],
                OffscreenCorner::BottomRight
            ),
            None,
            "a park edge that still belongs to a current display is not rewritten"
        );
    }

    #[test]
    fn the_owner_display_anchors_the_rescue_when_it_still_lists_the_space() {
        // Three displays: drop the middle one. The window's Space belongs to a
        // display that is still present, so it — not the active one — anchors.
        let displays = vec![
            display(
                "main",
                Rect::new(0.0, 0.0, 1000.0, 800.0),
                Some(SpaceId(7)),
                true,
            ),
            display(
                "third",
                Rect::new(4000.0, 0.0, 800.0, 600.0),
                Some(SpaceId(9)),
                false,
            ),
        ];
        let gone = display(
            "second",
            Rect::new(1000.0, 0.0, 1400.0, 900.0),
            Some(SpaceId(8)),
            false,
        );
        let parked = calculate_offscreen_rect(
            Size::new(500.0, 400.0),
            gone.visible_frame,
            OffscreenCorner::Right,
        );
        let reanchored =
            reanchored_park_frame(parked, &displays, &[SpaceId(9)], OffscreenCorner::Right)
                .expect("the window was parked on the gone display");
        assert_eq!(
            reanchored.origin,
            crate::Point::new(
                displays[1].visible_frame.origin.x + displays[1].visible_frame.size.width - 1.0,
                displays[1].visible_frame.origin.y + displays[1].visible_frame.size.height / 2.0
                    - 200.0
            ),
            "the owner display wins over the active display (ADR-0035)"
        );
    }

    #[test]
    fn no_display_to_anchor_to_leaves_the_park_frame_alone() {
        let deserted = vec![display(
            "second",
            Rect::new(1000.0, 0.0, 1200.0, 900.0),
            None,
            false,
        )];
        let parked = calculate_offscreen_rect(
            Size::new(400.0, 300.0),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            OffscreenCorner::BottomRight,
        );
        assert_eq!(
            reanchored_park_frame(
                parked,
                &deserted,
                &[SpaceId(9)],
                OffscreenCorner::BottomRight
            ),
            None,
            "with no display there is no active one to fall back to"
        );
        assert_eq!(
            reanchored_park_frame(parked, &[], &[SpaceId(9)], OffscreenCorner::BottomRight),
            None,
            "an empty inventory is not an anchor"
        );
    }

    use super::{ParallelRestoreService, RestoreGroup, RestoreService, group_windows_by_pid};
    use crate::{
        DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading, LiveWindow,
        Point, ProcessId, ReadError, Window, WindowFilterOptions, WindowId, WindowLayer,
        WindowLimits, WindowReading, WindowWriteError, WindowWriting,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;
    use std::time::Duration;

    const VISIBLE: Rect = Rect::new(0.0, 25.0, 1000.0, 700.0);
    const OFFSCREEN: Rect = Rect::new(2000.0, 100.0, 500.0, 400.0);

    #[test]
    fn candidates_group_by_application_with_windows_in_order() {
        let groups = group_windows_by_pid([
            (WindowId(5), Some(ProcessId(9))),
            (WindowId(2), Some(ProcessId(3))),
            (WindowId(7), Some(ProcessId(3))),
            (WindowId(4), None),
        ]);
        assert_eq!(
            groups,
            vec![
                RestoreGroup {
                    pid: Some(ProcessId(3)),
                    windows: vec![WindowId(2), WindowId(7)],
                },
                RestoreGroup {
                    pid: Some(ProcessId(9)),
                    windows: vec![WindowId(5)],
                },
                RestoreGroup {
                    pid: None,
                    windows: vec![WindowId(4)],
                },
            ],
            "groups are ordered by pid, windows ascending, unknown owners last"
        );
    }

    #[test]
    fn grouping_an_empty_plan_has_no_groups() {
        assert!(group_windows_by_pid([]).is_empty());
    }

    /// What one fake write saw.
    #[derive(Debug)]
    struct WriteRecord {
        window: WindowId,
        pid: ProcessId,
        thread: thread::ThreadId,
    }

    #[derive(Default)]
    struct FakeWorld {
        windows: Vec<Window>,
        frames: BTreeMap<WindowId, Rect>,
        spaces: BTreeMap<WindowId, Vec<SpaceId>>,
        /// Overrides the default single fake display when a test needs a
        /// multi-display topology.
        displays: Option<Vec<DisplayInfo>>,
        writes: Vec<WriteRecord>,
        refused: BTreeSet<WindowId>,
        fail_enumerations: usize,
        /// Windows whose live read reports the application keeping them out
        /// of the way (minimized), for the leave-alone boundary.
        minimized: BTreeSet<WindowId>,
        /// Windows whose live read reports `is_movable == false` while still
        /// carrying Accessibility facts.
        immovable: BTreeSet<WindowId>,
        /// Windows whose live read answers `Ok(None)`, as when the inventory
        /// lists a window its Accessibility element cannot describe.
        unreadable: BTreeSet<WindowId>,
        /// Writes in flight per application, to detect same-app overlap.
        active_by_pid: BTreeMap<ProcessId, usize>,
        /// Writes in flight across all applications, to detect overlap.
        active_total: usize,
        same_app_overlaps: usize,
        cross_app_overlaps: usize,
        /// Windows whose write call models a slow application.
        slow: BTreeMap<WindowId, Duration>,
    }

    fn pid_of(world: &FakeWorld, window_id: WindowId) -> ProcessId {
        world
            .windows
            .iter()
            .find(|window| window.id == window_id)
            .map(|window| window.pid)
            .unwrap_or(ProcessId(-1))
    }

    #[derive(Default)]
    struct RendezvousState {
        arrived: BTreeSet<ProcessId>,
        timeouts: usize,
    }

    /// Makes the first write of every application wait until every application
    /// has arrived. A concurrent restore always passes; a sequential one times
    /// out, which is what makes the overlap assertion deterministic.
    #[derive(Clone)]
    struct Rendezvous {
        state: Arc<(Mutex<RendezvousState>, Condvar)>,
        expected: usize,
    }

    impl Rendezvous {
        fn new(expected: usize) -> Self {
            Self {
                state: Arc::new((Mutex::new(RendezvousState::default()), Condvar::new())),
                expected,
            }
        }

        fn arrive(&self, pid: ProcessId) {
            if self.expected < 2 {
                return;
            }
            let (lock, condvar) = &*self.state;
            let mut state = lock.lock().unwrap();
            if state.arrived.contains(&pid) {
                return;
            }
            state.arrived.insert(pid);
            condvar.notify_all();
            let (mut state, timed_out) = condvar
                .wait_timeout_while(state, Duration::from_secs(2), |state| {
                    state.arrived.len() < self.expected
                })
                .unwrap();
            if timed_out.timed_out() && state.arrived.len() < self.expected {
                state.timeouts += 1;
            }
        }

        fn arrived(&self) -> usize {
            self.state.0.lock().unwrap().arrived.len()
        }

        fn timeouts(&self) -> usize {
            self.state.0.lock().unwrap().timeouts
        }
    }

    #[derive(Clone)]
    struct FakeDesktop(Arc<Mutex<FakeWorld>>);

    #[derive(Clone)]
    struct FakeWriter {
        world: Arc<Mutex<FakeWorld>>,
        rendezvous: Rendezvous,
    }

    #[derive(Clone, Default)]
    struct FakeDiagnostics(Arc<Mutex<Vec<DiagnosticEvent>>>);

    impl FakeDiagnostics {
        fn events(&self) -> Vec<DiagnosticEvent> {
            self.0.lock().unwrap().clone()
        }
    }

    impl DiagnosticsReporting for FakeDiagnostics {
        fn is_enabled(&self, level: DiagnosticLevel) -> bool {
            level != DiagnosticLevel::Debug
        }

        fn report(&self, event: DiagnosticEvent) {
            self.0.lock().unwrap().push(event);
        }
    }

    fn window(id: u32, pid: i32, cg_bounds: Rect) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: Some(format!("app-{pid}")),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(cg_bounds),
        }
    }

    fn live(window: &Window, frame: Option<Rect>) -> LiveWindow {
        LiveWindow {
            window: window.clone(),
            frame,
            title: Some(format!("window {}", window.id.0)),
            subrole: Some("StandardWindow".into()),
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    fn fake(
        windows: &[(u32, i32)],
        refused: &[u32],
        fail_enumerations: usize,
        expected_pids: usize,
    ) -> (FakeDesktop, FakeWriter, FakeDiagnostics, Rendezvous) {
        let world = Arc::new(Mutex::new(FakeWorld {
            windows: windows
                .iter()
                .map(|(id, pid)| window(*id, *pid, OFFSCREEN))
                .collect(),
            ..FakeWorld::default()
        }));
        {
            let mut world = world.lock().unwrap();
            for (id, _) in windows {
                world.frames.insert(WindowId(*id), OFFSCREEN);
                world.spaces.insert(WindowId(*id), vec![SpaceId(1)]);
            }
            world.fail_enumerations = fail_enumerations;
            for id in refused {
                world.refused.insert(WindowId(*id));
            }
        }
        let rendezvous = Rendezvous::new(expected_pids);
        (
            FakeDesktop(Arc::clone(&world)),
            FakeWriter {
                world,
                rendezvous: rendezvous.clone(),
            },
            FakeDiagnostics::default(),
            rendezvous,
        )
    }

    impl WindowReading for FakeDesktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            let mut world = self.0.lock().unwrap();
            if world.fail_enumerations > 0 {
                world.fail_enumerations -= 1;
                return Err(ReadError::Unavailable(
                    "AX window snapshot was invalidated".into(),
                ));
            }
            Ok(world.windows.clone())
        }

        fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            let world = self.0.lock().unwrap();
            if world.unreadable.contains(&window_id) {
                return Ok(None);
            }
            Ok(world
                .windows
                .iter()
                .find(|window| window.id == window_id)
                .map(|window| {
                    let mut live = live(window, world.frames.get(&window_id).copied());
                    if world.minimized.contains(&window_id) {
                        live.is_minimized = true;
                    }
                    if world.immovable.contains(&window_id) {
                        live.is_movable = false;
                    }
                    live
                }))
        }

        fn size_limits(&self, _window_id: WindowId) -> Result<WindowLimits, ReadError> {
            Ok(WindowLimits::unconstrained())
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }

        fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
            self.0.lock().unwrap().frames.get(&window_id).copied()
        }
    }

    impl DisplayAndSpaceReading for FakeDesktop {
        fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
            if let Some(displays) = self.0.lock().unwrap().displays.clone() {
                return Ok(displays);
            }
            Ok(vec![DisplayInfo {
                id: DisplayId("fake".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: VISIBLE,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(1),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(1)),
                name: "Fake".into(),
                is_active: true,
            }])
        }

        fn spaces(&self, _display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
            Ok(Some(vec![SpaceId(1)]))
        }

        fn current_space(&self, _display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
            Ok(Some(SpaceId(1)))
        }

        fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
            Ok(Some(25.0))
        }

        fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
            Ok(Some(SpaceId(1)))
        }

        fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
            Ok(self.0.lock().unwrap().spaces.get(&window_id).cloned())
        }
    }

    impl WindowWriting for FakeWriter {
        fn place(
            &self,
            window_id: WindowId,
            frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            let slow = self.world.lock().unwrap().slow.get(&window_id).copied();
            if let Some(duration) = slow {
                // Models an application whose main thread takes this long to
                // answer. The lock is released first, exactly like a real AX
                // call: other applications must keep running.
                thread::sleep(duration);
            }
            let pid = {
                let mut world = self.world.lock().unwrap();
                // A write counts as in flight from the moment it enters the
                // port, so the rendezvous below is observed as overlap.
                let pid = pid_of(&world, window_id);
                *world.active_by_pid.entry(pid).or_default() += 1;
                world.active_total += 1;
                if world.active_by_pid[&pid] > 1 {
                    world.same_app_overlaps += 1;
                }
                if world.active_total > 1 {
                    world.cross_app_overlaps += 1;
                }
                world.writes.push(WriteRecord {
                    window: window_id,
                    pid,
                    thread: thread::current().id(),
                });
                pid
            };
            self.rendezvous.arrive(pid);
            let mut world = self.world.lock().unwrap();
            let refused = world.refused.contains(&window_id);
            if !refused {
                world.frames.insert(window_id, frame);
            }
            *world.active_by_pid.get_mut(&pid).unwrap() -= 1;
            world.active_total -= 1;
            if refused {
                Err(WindowWriteError::Platform("synthetic refusal".into()))
            } else {
                Ok(())
            }
        }

        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
    }

    fn managed_and_parked(windows: &[(u32, i32)]) -> (Vec<WindowId>, Vec<WindowId>) {
        let ids = windows
            .iter()
            .map(|(id, _)| WindowId(*id))
            .collect::<Vec<_>>();
        (ids.clone(), ids)
    }

    /// One failed restore per refused window, in deterministic order.
    fn failed_windows(events: &[DiagnosticEvent]) -> Vec<String> {
        events
            .iter()
            .filter(|event| event.message == "window write refused")
            .filter_map(|event| event.fields.get("window").cloned())
            .collect()
    }

    /// A candidate the application keeps out of the way is not written — not
    /// even when it is this engine's own parked window that Accessibility
    /// describes as minimized — but the skip is no longer silent: it is
    /// diagnosed and counted, so `spool quit` cannot print a clean exit while
    /// a candidate window stays where it was (ADR-0032 — a skipped write is
    /// not a success).
    #[test]
    fn a_window_the_application_keeps_out_of_the_way_is_counted_not_skipped() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        desktop.0.lock().unwrap().minimized.insert(WindowId(10));
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(unrestored, 1, "a skipped candidate is not a restored one");
        assert!(
            diagnostics.events().iter().any(|event| {
                event.level == DiagnosticLevel::Error
                    && event.message
                        == "window restore skipped: the application keeps the window out of the way"
                    && event.fields.get("window").map(String::as_str) == Some("10")
            }),
            "the skip names the window instead of staying silent"
        );
        assert!(
            desktop.0.lock().unwrap().writes.is_empty(),
            "the window is still not written"
        );
    }

    /// A readable AX element that says `is_movable == false` leaves the write
    /// to the application, but the candidate still stays where it was — so
    /// the skip is diagnosed and counted instead of reported as a clean quit.
    #[test]
    fn a_window_the_application_refuses_to_move_is_counted_not_skipped() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        desktop.0.lock().unwrap().immovable.insert(WindowId(10));
        let managed = vec![WindowId(10)];

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert_eq!(unrestored, 1, "a skipped candidate is not a restored one");
        assert!(
            diagnostics.events().iter().any(|event| {
                event.message
                    == "window restore skipped: the application reports the window immovable"
            }),
            "the skip names the window instead of staying silent"
        );
        assert!(
            desktop.0.lock().unwrap().writes.is_empty(),
            "the window is still not written"
        );
    }

    /// A non-parked candidate whose live reads both answer nothing stays
    /// where it was — a missing fact, not "nothing left to restore" (the same
    /// rule the unreadable-inventory fallback follows) — so the skip is
    /// diagnosed and counted instead of reported as a clean quit.
    #[test]
    fn a_candidate_no_live_read_can_describe_is_counted_not_skipped() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        desktop.0.lock().unwrap().unreadable.insert(WindowId(10));
        let managed = vec![WindowId(10)];

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert_eq!(
            unrestored, 1,
            "an unreadable candidate is not a restored one"
        );
        assert!(
            diagnostics.events().iter().any(|event| {
                event.message == "window restore skipped: the window could not be read"
            }),
            "the skip names the window instead of staying silent"
        );
        assert!(
            desktop.0.lock().unwrap().writes.is_empty(),
            "nothing was attempted for a window that cannot be read"
        );
    }

    #[test]
    fn parallel_restore_runs_one_application_at_a_time_and_overlaps_different_ones() {
        // Two applications, two windows each: the same app must stay serial,
        // different apps must be able to overlap.
        let windows = [(10, 1), (11, 1), (20, 2), (21, 2)];
        let (desktop, writer, diagnostics, rendezvous) = fake(&windows, &[], 0, 2);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(unrestored, 0);
        assert_eq!(
            rendezvous.arrived(),
            2,
            "both applications reached their first write at the same time"
        );
        assert_eq!(
            rendezvous.timeouts(),
            0,
            "a sequential restore would have timed out here"
        );

        let world = desktop.0.lock().unwrap();
        assert_eq!(
            world.writes.len(),
            4,
            "every window is written exactly once"
        );
        assert_eq!(
            world.same_app_overlaps, 0,
            "two writes of one application must never be in flight together"
        );
        assert!(
            world.cross_app_overlaps > 0,
            "writes of different applications must be able to overlap"
        );
        let threads_by_pid = |pid: ProcessId| {
            let mut threads = world
                .writes
                .iter()
                .filter(|write| write.pid == pid)
                .map(|write| write.thread)
                .collect::<Vec<_>>();
            threads.dedup();
            threads
        };
        let first_app_threads = threads_by_pid(ProcessId(1));
        let second_app_threads = threads_by_pid(ProcessId(2));
        assert_eq!(
            first_app_threads.len(),
            1,
            "one application is restored by one worker, in order"
        );
        assert_eq!(second_app_threads.len(), 1);
        assert_ne!(
            first_app_threads[0], second_app_threads[0],
            "different applications are restored by different workers"
        );
        let windows_by_pid = |pid: ProcessId| {
            world
                .writes
                .iter()
                .filter(|write| write.pid == pid)
                .map(|write| write.window)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            windows_by_pid(ProcessId(1)),
            vec![WindowId(10), WindowId(11)],
            "one application's windows keep their order inside the group"
        );
        assert_eq!(
            windows_by_pid(ProcessId(2)),
            vec![WindowId(20), WindowId(21)]
        );
        assert!(
            world
                .frames
                .values()
                .all(|frame| super::frame_is_visible(*frame, &[VISIBLE])),
            "every window landed on screen"
        );
        let summary = diagnostics
            .events()
            .into_iter()
            .find(|event| event.message == "restore ran per application")
            .expect("the pass records that it ran per application");
        assert_eq!(summary.fields.get("groups").map(String::as_str), Some("2"));
        assert_eq!(
            summary.fields.get("max_parallel").map(String::as_str),
            Some("8")
        );
    }

    #[test]
    fn parallel_restore_emits_diagnostics_in_application_then_window_order() {
        let windows = [(10, 1), (11, 1), (20, 2), (21, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[11, 21], 0, 2);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(unrestored, 2, "the refused windows are counted");
        assert_eq!(
            failed_windows(&diagnostics.events()),
            vec!["11".to_string(), "21".to_string()],
            "one group's lines are emitted together, in pid order, whatever order the workers finished"
        );
    }

    #[test]
    fn parallel_restore_counts_every_window_when_the_deadline_is_already_spent() {
        let windows = [(10, 1), (11, 1), (20, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .with_deadline(Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(
            unrestored, 3,
            "windows left behind by the deadline are unrestored, not success"
        );
        let deadline_events = diagnostics
            .events()
            .into_iter()
            .filter(|event| event.message == "restore deadline exceeded")
            .collect::<Vec<_>>();
        assert_eq!(deadline_events.len(), 2, "one record per application group");
        assert!(
            diagnostics.events().iter().all(|event| {
                event.message != "restore deadline exceeded"
                    || event
                        .fields
                        .get("remaining_windows")
                        .is_some_and(|value| value.parse::<usize>().unwrap_or(0) > 0)
            }),
            "the record names how many windows were not attempted"
        );
    }

    #[test]
    fn restore_retries_an_inventory_read_invalidated_by_the_snapshot() {
        let windows = [(10, 1), (11, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 2, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(unrestored, 0);
        assert!(
            !diagnostics
                .events()
                .iter()
                .any(|event| event.message == "restore window enumeration failed"),
            "a retry that succeeds is not a failure"
        );
        assert!(
            desktop
                .0
                .lock()
                .unwrap()
                .frames
                .values()
                .all(|frame| super::frame_is_visible(*frame, &[VISIBLE]))
        );
    }

    /// The shared snapshot can answer from a generation captured before the
    /// park writes, so its `cg_bounds` can still show an onscreen frame for a
    /// window the engine has since written offscreen. Candidacy follows the
    /// WindowServer frame — the generation-free compositor truth the landing
    /// verdict already trusts — not the snapshot, or the pass reports a clean
    /// quit while the window stays parked offscreen.
    #[test]
    fn a_stale_snapshot_cg_frame_does_not_hide_an_offscreen_window_from_the_plan() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        {
            let mut world = desktop.0.lock().unwrap();
            // The snapshot generation predates the write that parked the
            // window: its cg_bounds still show the frame the WindowServer has
            // since replaced with the parked one.
            world.windows[0].cg_bounds = Some(VISIBLE);
            world.frames.insert(WindowId(10), OFFSCREEN);
        }
        let managed = vec![WindowId(10)];

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert_eq!(unrestored, 0);
        assert_eq!(
            desktop.0.lock().unwrap().writes.len(),
            1,
            "the offscreen window is a candidate even though the snapshot still shows it on screen"
        );
        let frame = desktop.0.lock().unwrap().frames[&WindowId(10)];
        assert!(
            super::frame_is_visible(frame, &[VISIBLE]),
            "the window the snapshot wrongly called onscreen is restored: {frame:?}"
        );
    }

    /// The restore target comes from the same ownership rule as presentation
    /// and the dump (ADR-0035). `left` merely lists the window's background
    /// Space; `right` shows it. The deleted "first display that lists it"
    /// scan centred this window on `left`.
    #[test]
    fn a_background_space_restores_onto_the_display_that_owns_it() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        let left = Rect::new(0.0, 25.0, 1000.0, 700.0);
        let right = Rect::new(1000.0, 25.0, 1200.0, 800.0);
        {
            let mut world = desktop.0.lock().unwrap();
            world.spaces.insert(WindowId(10), vec![SpaceId(2)]);
            // The default fake frame overlaps the right display; move it well
            // past both so the restore pass sees an offscreen window.
            let far_away = Rect::new(2600.0, 100.0, 500.0, 400.0);
            world.windows[0].cg_bounds = Some(far_away);
            world.frames.insert(WindowId(10), far_away);
            world.displays = Some(vec![
                DisplayInfo {
                    id: DisplayId("left".into()),
                    frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                    visible_frame: left,
                    menu_bar_height: 25.0,
                    spaces: Some(vec![
                        SpaceInfo {
                            id: SpaceId(1),
                            kind: SpaceType::UserDesktop,
                        },
                        SpaceInfo {
                            id: SpaceId(2),
                            kind: SpaceType::UserDesktop,
                        },
                    ]),
                    current_space: Some(SpaceId(1)),
                    name: "Left".into(),
                    is_active: false,
                },
                DisplayInfo {
                    id: DisplayId("right".into()),
                    frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
                    visible_frame: right,
                    menu_bar_height: 25.0,
                    spaces: Some(vec![SpaceInfo {
                        id: SpaceId(2),
                        kind: SpaceType::UserDesktop,
                    }]),
                    current_space: Some(SpaceId(2)),
                    name: "Right".into(),
                    is_active: true,
                },
            ]);
        }
        let managed = vec![WindowId(10)];

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert_eq!(unrestored, 0);
        let frame = desktop.0.lock().unwrap().frames[&WindowId(10)];
        assert_eq!(frame, centered(super::RESTORE_SIZE, right));
        assert!(
            !super::frame_is_visible(frame, &[left]),
            "the window is not restored onto the display that only lists its Space: {frame:?}"
        );
    }

    #[test]
    fn an_unreadable_inventory_still_restores_parked_windows_and_counts_failures() {
        // More failures than retries: the inventory never becomes readable.
        let windows = [(10, 1), (20, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[10, 20], 10, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(
            unrestored, 3,
            "the failed inventory read counts too: every refused parked window plus one incomplete pass"
        );
        assert_eq!(
            desktop.0.lock().unwrap().writes.len(),
            2,
            "the engine's own parked windows are still attempted without the inventory"
        );
        assert!(
            diagnostics
                .events()
                .iter()
                .any(|event| event.message == "restore window enumeration failed"),
            "the read failure is still diagnosed"
        );
    }

    #[test]
    fn an_unreadable_inventory_can_still_restore_parked_windows_cleanly() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(
            unrestored, 1,
            "the parked window landed, but the unreadable inventory is still one unfinished pass"
        );
        assert!(super::frame_is_visible(
            desktop.0.lock().unwrap().frames[&WindowId(10)],
            &[VISIBLE]
        ));
    }

    /// A pass that could not enumerate cannot claim it restored everything:
    /// managed windows may still be offscreen and unknown to the pass, and a
    /// parked window that "landed" is only a readback, not a complete plan.
    /// The failed read itself must therefore count toward `unrestored`, even
    /// when no parked window was refused (ADR-0032 — a failed read is not
    /// "nothing left to restore").
    #[test]
    fn an_unreadable_inventory_is_never_a_clean_restore_pass() {
        let windows = [(10, 1), (20, 2), (30, 3)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
        let (managed, _) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert!(
            unrestored > 0,
            "a pass with an unreadable inventory must not report a clean quit: {unrestored}"
        );
        assert!(
            diagnostics
                .events()
                .iter()
                .any(|event| event.message == "restore window enumeration failed"),
            "the read failure is diagnosed"
        );
    }

    #[test]
    fn an_unreadable_inventory_is_never_a_clean_parallel_restore_pass() {
        let windows = [(10, 1), (20, 2), (30, 3)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 3);
        let (managed, _) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert!(
            unrestored > 0,
            "a parallel pass with an unreadable inventory must not report a clean quit: {unrestored}"
        );
        assert!(
            diagnostics
                .events()
                .iter()
                .any(|event| event.message == "restore window enumeration failed"),
            "the read failure is diagnosed"
        );
    }

    #[test]
    fn a_slow_application_does_not_hold_up_other_groups_and_loses_only_its_remaining_windows() {
        let windows = [(10, 1), (11, 1), (20, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        desktop
            .0
            .lock()
            .unwrap()
            .slow
            .insert(WindowId(10), Duration::from_millis(900));
        let (managed, parked) = managed_and_parked(&windows);

        let started = std::time::Instant::now();
        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .with_deadline(Duration::from_millis(300))
            .graceful_restore(&managed, &parked);
        let elapsed = started.elapsed();

        assert_eq!(
            unrestored, 1,
            "only the window the spent budget left unattempted is counted"
        );
        assert!(
            elapsed < Duration::from_secs(3),
            "the pass waits for the slow call, not for the group"
        );
        let world = desktop.0.lock().unwrap();
        assert!(
            super::frame_is_visible(world.frames[&WindowId(20)], &[VISIBLE]),
            "the other application finished while the slow one was in flight"
        );
        assert!(
            super::frame_is_visible(world.frames[&WindowId(10)], &[VISIBLE]),
            "the slow write that was already in flight still lands"
        );
        assert_eq!(
            world.frames[&WindowId(11)],
            OFFSCREEN,
            "no new window starts after the deadline"
        );
        assert!(
            !world
                .writes
                .iter()
                .any(|write| write.window == WindowId(11)),
            "the unattempted window has no write"
        );
        drop(world);

        let deadline_events = diagnostics
            .events()
            .into_iter()
            .filter(|event| event.message == "restore deadline exceeded")
            .collect::<Vec<_>>();
        assert_eq!(deadline_events.len(), 1, "one record for the slow group");
        assert_eq!(
            deadline_events[0]
                .fields
                .get("remaining_windows")
                .map(String::as_str),
            Some("1")
        );
        assert_eq!(
            deadline_events[0].fields.get("pid").map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn an_unreadable_inventory_stops_at_the_pass_deadline_too() {
        let windows = [(10, 1), (20, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .with_deadline(Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(
            unrestored, 3,
            "the no-inventory fallback counts the two unattempted windows plus the failed read"
        );
        assert!(
            desktop.0.lock().unwrap().writes.is_empty(),
            "the fallback starts no work after the deadline"
        );
        let events = diagnostics.events();
        let deadline = events
            .iter()
            .find(|event| event.message == "restore deadline exceeded")
            .expect("the fallback reports the spent budget");
        assert_eq!(
            deadline.fields.get("remaining_windows").map(String::as_str),
            Some("2")
        );
        assert!(
            !deadline.fields.contains_key("pid"),
            "the no-inventory path cannot name an application group"
        );
    }
}
