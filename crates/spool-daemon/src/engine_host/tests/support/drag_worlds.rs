//! Worlds and assertions for pointer-driven drag tests: the native press world,
//! the stand-in click target, and the refused-click checks.

use super::*;
use spool_domain::LogicalWindowId;

/// A host whose only stand-in covers `rect`, with the two-window drag tree
/// imported and the frame-zero activation log cleared. `displays_override` is
/// installed before the host starts, so the startup reconcile sees the same
/// inventory a test will click in; `None` keeps the single default display.
pub(crate) fn host_with_stand_in_click_target(
    rect: Rect,
    displays_override: Option<Vec<DisplayInfo>>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
) {
    let (host, world, _) = host_with_stand_in_click_target_and_diagnostics(rect, displays_override);
    (host, world)
}

/// Same host as [`host_with_stand_in_click_target`], keeping the engine
/// diagnostic sink so a test can pin the refusal's level and aggregation.
pub(crate) fn host_with_stand_in_click_target_and_diagnostics(
    rect: Rect,
    displays_override: Option<Vec<DisplayInfo>>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let standins = TestStandIns {
        stand_in: Some((LogicalWindowId(1), rect)),
        ..Default::default()
    };
    let (mut host, world, diagnostics) = host_with_state_and_stand_ins(Box::new(standins));
    if let Some(displays) = displays_override {
        world.borrow_mut().displays = displays;
    }
    host.start();
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .focused_on_window(WindowId(2)),
    );
    {
        let mut world = world.borrow_mut();
        world.activated.clear();
        world.raised.clear();
        world.backdrop.clear();
    }
    let _ = host.scheduler.take_for_tick();
    (host, world, diagnostics)
}

pub(crate) fn click_pointer_at(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
    point: Point,
) {
    world.borrow_mut().pointer = point;
    world.borrow_mut().hit_test_order.clear();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
}

/// A refused click is not a Spool interaction at all: no Window Activation, no
/// Focus Backdrop, no focus move, and no drag of either kind.
pub(crate) fn assert_click_was_not_a_spool_interaction(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
) {
    assert!(
        world.borrow().activated.is_empty(),
        "a refused click must not activate"
    );
    assert!(world.borrow().backdrop.is_empty());
    // A refused click leaves the system focus where it was; the daemon reports
    // exactly that fact and records none of its own.
    let expected_focus = world.borrow().focused_now.or(world.borrow().focused_window);
    assert_eq!(host.focused_window_id(), expected_focus);
    assert!(
        host.slot_drag.is_none(),
        "a refused click must not drag a slot"
    );
    assert!(
        !host.split_handle_drag.is_active(),
        "a refused click must not drag a Split Handle"
    );
}

/// The world a native-drag press test needs: two managed windows on one
/// display, the WindowServer hit-test order naming window 1 under the
/// pointer, and a settled baseline so a later write is attributable to the
/// convergence pass, not the start-up layout.
pub(crate) fn native_press_world() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    // The start-up pass registered geometry echoes for the windows it wrote;
    // clear them so a test's moved fact is a genuine external move, not an
    // absorbed echo of the fixture's own write.
    absorb_settled_layout_echoes(&mut host);
    world.borrow_mut().hit_test_order = vec![
        hit_test_window(
            WindowId(1),
            WindowLayer::Normal,
            Rect::new(0.0, 25.0, 500.0, 750.0),
            false,
        ),
        hit_test_window(
            WindowId(2),
            WindowLayer::Normal,
            Rect::new(500.0, 25.0, 500.0, 750.0),
            false,
        ),
    ];
    (host, world, diagnostics)
}

pub(crate) fn native_press_mouse_down(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    point: Point,
) {
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point,
    });
}
