//! The Space-switch Toast's daemon-side judgement (`.scratch/toast/spec.md`).
//!
//! The platform draws; these tests lock when a Toast is owed: only after the
//! engine really adopted a new Space, with the owner display's Space-strip
//! position and length, and never while the Toast switch is off.

use super::super::*;

fn toast_host(
    displays: Vec<DisplayInfo>,
    space: SpaceId,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingInteraction,
) {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    // The startup Space is not a landing: pin the world before `start` so the
    // first observation is the Space the test begins on.
    {
        let mut world = world.borrow_mut();
        world.displays = displays;
        world.space = space;
    }
    host.start();
    (host, world, interaction)
}

fn toasts(interaction: &RecordingInteraction) -> Vec<ToastRecord> {
    interaction.toasts.borrow().clone()
}

/// One reconcile pass, as the engine loop runs it: the sync adopt the Space
/// and the Toast judgement follows the adoption.
fn land_space(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>) {
    host.sync_windows(spool_domain::PassOrigin::Background);
    host.present_space_toast_after_space_change();
}

#[test]
fn a_space_switch_landing_announces_the_strip_position_and_length() {
    let (mut host, world, interaction) = toast_host(
        vec![single_display_with_strip(&[1, 2, 4, 5], 1)],
        SpaceId(1),
    );
    land_space(&mut host);
    assert!(
        toasts(&interaction).is_empty(),
        "the startup Space is not a landing and owes no Toast"
    );

    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[1, 2, 4, 5], 2)];
        world.space = SpaceId(2);
    }
    land_space(&mut host);

    let shown = toasts(&interaction);
    assert_eq!(shown.len(), 1, "exactly one Toast per landing: {shown:?}");
    assert_eq!(
        shown[0].0,
        DisplayId("main".into()),
        "the Toast belongs to the new Space's owner display"
    );
    assert_eq!(
        shown[0].3,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        "the Toast window is anchored to that display's frame"
    );
    assert_eq!(
        shown[0].1,
        spool_domain::ToastText::new("2 / 4"),
        "the text is the Space's position in its display's own strip"
    );
    assert_eq!(
        shown[0].2,
        Rect::new(0.0, 25.0, 1000.0, 750.0),
        "the Toast is placed against the owner display's visible frame"
    );
}

#[test]
fn the_hint_counts_the_strip_not_the_engine_known_spaces() {
    // Four Known Spaces but a two-Space strip: the second Space is `2 / 2`.
    // The cross-display Known Spaces order is exactly what ticket 02 removed.
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    for id in [3_u64, 4] {
        host.spaces.ensure_space(SpaceId(id));
    }
    land_space(&mut host);
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[1, 2], 2)];
        world.space = SpaceId(2);
    }
    land_space(&mut host);

    let shown = toasts(&interaction);
    assert_eq!(shown.len(), 1, "one Toast per landing: {shown:?}");
    assert_eq!(
        shown[0].1,
        spool_domain::ToastText::new("2 / 2"),
        "the total is the strip's length, never the Known Spaces count"
    );
}

#[test]
fn a_one_space_strip_draws_nothing() {
    // Four Known Spaces, but the owner display lists only the Space it shows:
    // `1 / 1` is not a hint.
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1], 1)], SpaceId(1));
    for id in [2_u64, 3, 4] {
        host.spaces.ensure_space(SpaceId(id));
    }
    land_space(&mut host);
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[2], 2)];
        world.space = SpaceId(2);
    }
    land_space(&mut host);
    assert!(
        toasts(&interaction).is_empty(),
        "a one-Space strip owes no Toast"
    );
}

#[test]
fn the_toast_lands_on_the_new_spaces_display_panel() {
    let (mut host, world, interaction) =
        toast_host(side_by_side_displays(SpaceId(7), SpaceId(8)), SpaceId(7));
    land_space(&mut host);
    // The reconcile pass adopts the Space the user is looking at; this test
    // pins that adoption and asks the judgement where it draws.
    {
        let mut world = world.borrow_mut();
        world.displays[1].spaces = Some(vec![
            spool_domain::SpaceInfo {
                id: SpaceId(8),
                kind: spool_domain::SpaceType::UserDesktop,
            },
            spool_domain::SpaceInfo {
                id: SpaceId(9),
                kind: spool_domain::SpaceType::UserDesktop,
            },
        ]);
        world.space = SpaceId(8);
    }
    host.spaces.switch_space(SpaceId(8));
    host.present_space_toast_after_space_change();

    let shown = toasts(&interaction);
    assert_eq!(shown.len(), 1, "one Toast per landing: {shown:?}");
    assert_eq!(shown[0].0, DisplayId("right".into()));
    assert_eq!(
        shown[0].1,
        spool_domain::ToastText::new("1 / 2"),
        "the ordinal reads the right display's strip"
    );
    assert_eq!(
        shown[0].2,
        Rect::new(1000.0, 25.0, 1200.0, 850.0),
        "the Toast is placed against the new Space's own display"
    );
    assert_eq!(
        shown[0].3,
        Rect::new(1000.0, 0.0, 1200.0, 900.0),
        "its window is anchored to that display's full frame"
    );
}

#[test]
fn a_disabled_toast_switch_draws_nothing() {
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    host.spaces.update_layout_config(|config| {
        config.toast.enabled = false;
    });
    host.spaces.ensure_space(SpaceId(2));
    land_space(&mut host);
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[1, 2], 2)];
        world.space = SpaceId(2);
    }
    land_space(&mut host);
    assert!(
        toasts(&interaction).is_empty(),
        "`toast.enabled = false` produces no Toast at all"
    );
}

#[test]
fn an_unadopted_space_switch_draws_nothing() {
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    host.spaces.ensure_space(SpaceId(2));
    land_space(&mut host);

    // The display inventory cannot be read, so the pass adopts nothing: the
    // switch never landed and must not be announced.
    world.borrow_mut().fail_displays = true;
    land_space(&mut host);
    assert!(
        toasts(&interaction).is_empty(),
        "a failed switch landing owes no Toast"
    );
}

/// The resident Toast windows follow the display inventory: the refresh path
/// that already reads displays hands the same list to the Toast presenter, so
/// a hot-plugged display gets a window without an extra system call.
#[test]
fn the_resident_toast_windows_follow_the_display_inventory() {
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    land_space(&mut host);
    let synced = interaction.toast_displays.borrow().clone();
    let last = synced
        .last()
        .expect("the refresh path syncs the Toast windows");
    assert_eq!(
        last,
        &vec![(DisplayId("main".into()), Rect::new(0.0, 0.0, 1000.0, 800.0))],
        "one resident Toast anchor per active display"
    );

    // A second display joins: the next refresh syncs the new set.
    {
        let mut world = world.borrow_mut();
        world.displays = side_by_side_displays(SpaceId(1), SpaceId(2));
        world.space = SpaceId(1);
    }
    land_space(&mut host);
    let synced = interaction.toast_displays.borrow().clone();
    let last = synced
        .last()
        .expect("the refresh path syncs the Toast windows");
    assert_eq!(
        last.len(),
        2,
        "both displays own a resident Toast window: {last:?}"
    );
}
