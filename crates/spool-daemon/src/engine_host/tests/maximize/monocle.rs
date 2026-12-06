//! Monocle's own behavior: the direct handoff's write set, the exit paths that
//! keep the mode on, and the freeze branches of the target rule
//! (ADR-0023 2026-12-06 Amendment, `.scratch/focus-truth-monocle` §E).

use super::super::*;
use crate::engine_host::EngineDesktop;

fn press_monocle_on<D, W, G>(
    host: &mut EngineHost<D, W, G>,
    world: &Rc<RefCell<TestWorld>>,
    window: WindowId,
) where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    world.borrow_mut().focused_window = Some(window);
    host.note_focus_event(Some(window));
    world.borrow_mut().focused_window = Some(window);
    host.note_focus_event(Some(window));
    world.borrow_mut().focused_now = Some(window);
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
}

fn focus_event<D, W, G>(
    host: &mut EngineHost<D, W, G>,
    world: &Rc<RefCell<TestWorld>>,
    window: WindowId,
) where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    world.borrow_mut().focused_window = Some(window);
    world.borrow_mut().focused_now = Some(window);
    host.on_system_event(SystemEvent::FocusChanged(Some(window)));
}

#[test]
fn monocle_handoff_writes_exactly_the_outgoing_and_incoming_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(host.spaces.maximize_target(), Some(WindowId(1)));
    let before = world.borrow().events.borrow().len();

    focus_event(&mut host, &world, WindowId(2));

    let writes = world
        .borrow()
        .events
        .borrow()
        .iter()
        .skip(before)
        .filter(|event| event.starts_with("write:"))
        .cloned()
        .collect::<BTreeSet<_>>();
    assert_eq!(
        writes,
        ["write:1", "write:2"]
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>(),
        "the handoff touches only the outgoing and incoming windows: {writes:?}"
    );
    assert_eq!(
        host.spaces.maximize_target(),
        Some(WindowId(2)),
        "the incoming window holds the frame"
    );
    assert_eq!(world.borrow().frames.get(&WindowId(2)), Some(&display));
    let previous = world.borrow().frames[&WindowId(1)];
    assert!(
        !spool_domain::frame_is_visible(previous, &[display]),
        "the outgoing window parks: {previous:?}"
    );
    // The outgoing target is now a parked neighbour, so the mode's own exit
    // restores it into whatever the chain gives it.
    assert!(
        host.spaces
            .maximize_for_space(SpaceId(7))
            .is_some_and(|state| state.parked_return_frames.contains_key(&WindowId(1)),)
    );
}

#[test]
fn closing_the_monocle_target_leaves_the_mode_on_for_the_next_tiled_focus() {
    let (mut host, world, _) = host_with_state();
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    assert!(host.spaces.is_monocle_in_space(SpaceId(7)));

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.spaces.maximize_target(),
        None,
        "a closed target leaves no maximize behind"
    );
    assert!(
        host.spaces.is_monocle_in_space(SpaceId(7)),
        "the mode itself stays on"
    );
    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display);
    let node = tree
        .find_leaf(WindowId(2))
        .map(|(node_id, _)| node_id)
        .expect("window 2 remains in the chain");
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        layouts.get(&node),
        "the surviving window sits in the ordinary layout meanwhile"
    );

    // The system focuses the surviving tiled window: the mode maximizes it
    // without another press.
    focus_event(&mut host, &world, WindowId(2));
    assert_eq!(host.spaces.maximize_target(), Some(WindowId(2)));
    assert_eq!(world.borrow().frames.get(&WindowId(2)), Some(&display));
}

#[test]
fn monocle_freezes_when_a_sheet_owns_the_focus() {
    let (mut host, world, _) = host_with_state();
    let mut sheet = live_window(WindowId(31));
    sheet.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(sheet);
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let sheet_frame = Rect::new(200.0, 200.0, 400.0, 300.0);
    world.borrow_mut().frames.insert(WindowId(31), sheet_frame);
    world.borrow_mut().events.borrow_mut().clear();

    focus_event(&mut host, &world, WindowId(31));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(WindowId(1)),
        "a sheet taking the focus never replaces or clears the target"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the maximized window is not re-laid out"
    );
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("write:")),
        "a non-standard focus produces no layout write: {:?}",
        world.borrow().events.borrow()
    );
}

#[test]
fn monocle_freezes_while_the_focus_names_another_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    // Space 8 owns window 5 without ever becoming the engine's current Space,
    // which is the case the target rule freezes on.
    host.spaces.ensure_space(SpaceId(8));
    assert_eq!(
        host.spaces.reconcile_live_window_in_space(
            SpaceId(8),
            &live_window(WindowId(5)),
            Rect::default(),
            FocusOwner::None,
        ),
        Some(WindowClass::Tiled)
    );
    assert_eq!(
        host.spaces.window_space(WindowId(5)),
        Some(SpaceId(8)),
        "the fixture knows window 5 in Space 8"
    );
    press_monocle_on(&mut host, &world, WindowId(1));
    let target_before = host.spaces.maximize_target();
    assert_eq!(target_before, Some(WindowId(1)));

    focus_event(&mut host, &world, WindowId(5));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(WindowId(1)),
        "a focus in another Space freezes this Space's target"
    );
    assert!(host.spaces.is_maximizing());
}

#[test]
fn monocle_clears_the_target_for_an_unmanaged_standard_window_without_stealing_focus() {
    let (mut host, world, _) = host_with_state();
    // An ordinary AX standard window that no Known Space manages.
    world.borrow_mut().windows.push(live_window(WindowId(77)));
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let activated_before = world.borrow().activated.len();

    focus_event(&mut host, &world, WindowId(77));

    assert_eq!(
        host.spaces.maximize_target(),
        None,
        "an unmanaged standard window clears the target; it is never maximized"
    );
    assert!(
        host.spaces.is_monocle_in_space(SpaceId(7)),
        "the mode stays on for the next tiling focus"
    );
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display);
    for window_id in [WindowId(1), WindowId(2)] {
        let node = tree
            .find_leaf(window_id)
            .map(|(node_id, _)| node_id)
            .expect("both windows stay in the chain");
        assert_eq!(
            world.borrow().frames.get(&window_id),
            layouts.get(&node),
            "{window_id:?} returns to its ordinary container"
        );
    }
    assert_eq!(
        world.borrow().activated.len(),
        activated_before,
        "the focus-driven restore must not activate the window the user left: {:?}",
        world.borrow().activated
    );
}

#[test]
fn an_unreadable_focus_fact_freezes_the_target() {
    let (mut host, world, _) = host_with_state();
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;

    world.borrow_mut().fail_focused_window = true;
    host.on_system_event(SystemEvent::FocusChanged(None));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(WindowId(1)),
        "a focus event that names no window is not evidence of a change"
    );
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&display));
}
