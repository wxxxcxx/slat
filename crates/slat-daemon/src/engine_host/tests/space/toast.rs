//! The Space-switch Toast's daemon-side judgement (`.scratch/toast-window/spec.md`).
//!
//! The platform draws; these tests lock when a Toast is owed: on the shortcut
//! path the hint goes out before the system switch is dispatched, on the
//! native path it goes out at the `SpaceChanged` entry point without an AX
//! snapshot or a reconcile, and the landing for an already-announced target
//! never repeats it.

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
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    // The startup Space is not a landing: pin the world before `start` so the
    // first reconcile seeds the edge with the Space the test begins on.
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

/// One reconcile pass, as the engine loop runs it: the sync adopts the Space,
/// the startup seed records it silently, and the native judgement follows.
fn land_space(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>) {
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    host.seed_space_toast_if_uninitialized();
    host.present_space_toast_on_space_changed();
}

fn primaries(interaction: &RecordingInteraction) -> Vec<String> {
    toasts(interaction)
        .into_iter()
        .map(|(_, text, _, _)| text.primary)
        .collect()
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
        slat_platform_api::legacy::ToastText::new("Space 2 / 4"),
        "the text is the Space's position in its display's own strip"
    );
    assert_eq!(
        shown[0].2,
        Rect::new(0.0, 25.0, 1000.0, 750.0),
        "the Toast is placed against the owner display's visible frame"
    );
}

#[test]
fn a_shortcut_switch_pre_announces_and_the_landing_does_not_repeat() {
    let (mut host, world, interaction) = toast_host(
        vec![single_display_with_strip(&[1, 2, 4, 5], 1)],
        SpaceId(1),
    );
    land_space(&mut host);

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(2))),
        SpaceSwitchCommandOutcome::Switched
    );
    // The hint is out before the switch returned, so it cannot be waiting on
    // the readback or the reconcile behind it.
    assert_eq!(
        primaries(&interaction),
        vec!["Space 2 / 4".to_string()],
        "the shortcut path announces its target immediately"
    );

    // The system's landing notification for the same Space arrives later.
    world.borrow_mut().space_switch_requests.clear();
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        toasts(&interaction).len(),
        1,
        "the landing for an already-announced target stays silent"
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(2)));
}

#[test]
fn a_refused_shortcut_switch_restores_the_dedupe_edge() {
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    land_space(&mut host);

    world.borrow_mut().switch_space_outcome = slat_platform_api::legacy::SpaceSwitchOutcome::Failed;
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(2))),
        SpaceSwitchCommandOutcome::Failed
    );
    assert_eq!(
        primaries(&interaction),
        vec![
            "Space 2 / 2".to_string(),
            "Could not switch Space".to_string(),
        ],
        "the intent went out before the refused gesture, followed by the refusal warning"
    );

    // The refused switch did not move the user: the edge is back on Space 1,
    // so a later successful switch to the same target is still a landing.
    world.borrow_mut().switch_space_outcome =
        slat_platform_api::legacy::SpaceSwitchOutcome::Switched;
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(2))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        primaries(&interaction),
        vec![
            "Space 2 / 2".to_string(),
            "Could not switch Space".to_string(),
            "Space 2 / 2".to_string(),
        ],
        "a restored edge lets the retried switch draw again"
    );
}

#[test]
fn a_refused_shortcut_switch_leaves_the_native_landing_owed() {
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    land_space(&mut host);

    world.borrow_mut().switch_space_outcome =
        slat_platform_api::legacy::SpaceSwitchOutcome::Unsupported;
    host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(2)));
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[1, 2], 2)];
        world.space = SpaceId(2);
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        primaries(&interaction),
        vec![
            "Space 2 / 2".to_string(),
            "Could not switch Space".to_string(),
            "Space 2 / 2".to_string(),
        ],
        "after a refusal the native landing still announces the Space"
    );
}

#[test]
fn a_shortcut_noop_draws_nothing() {
    let (mut host, _world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    land_space(&mut host);
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(1))),
        SpaceSwitchCommandOutcome::Noop
    );
    assert!(
        toasts(&interaction).is_empty(),
        "a switch that changes nothing owes no Toast"
    );
}

#[test]
fn a_native_space_change_draws_without_the_ax_snapshot_or_a_tick() {
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    land_space(&mut host);
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[1, 2], 2)];
        world.space = SpaceId(2);
        // The AX inventory is still invalidated: the event entry must not
        // wait for a snapshot generation or a reconcile pass to draw.
        world.fail_windows = true;
    }
    let completed_before = host.completed_reconciles;
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        primaries(&interaction),
        vec!["Space 2 / 2".to_string()],
        "the native landing draws at the event entry"
    );
    assert_eq!(
        host.completed_reconciles, completed_before,
        "no reconcile pass ran for the hint"
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(1)));
}

#[test]
fn a_refused_switch_before_seeding_still_lets_the_next_landing_draw() {
    // No reconcile has happened yet, so the edge is uninitialized. A refused
    // shortcut must not leave it uninitialized: that would swallow the next
    // real landing as a "first observation".
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    world.borrow_mut().switch_space_outcome = slat_platform_api::legacy::SpaceSwitchOutcome::Failed;
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(2))),
        SpaceSwitchCommandOutcome::Failed
    );
    assert_eq!(
        primaries(&interaction),
        vec![
            "Space 2 / 2".to_string(),
            "Could not switch Space".to_string(),
        ],
        "the intent drew and the refusal warned"
    );
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[1, 2], 2)];
        world.space = SpaceId(2);
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        primaries(&interaction),
        vec![
            "Space 2 / 2".to_string(),
            "Could not switch Space".to_string(),
            "Space 2 / 2".to_string(),
        ],
        "the rolled-back edge still treats the native landing as new"
    );
}

#[test]
fn a_superseded_switch_keeps_the_newest_announced_edge() {
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    land_space(&mut host);
    world.borrow_mut().switch_space_outcome =
        slat_platform_api::legacy::SpaceSwitchOutcome::Superseded;
    host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(2)));
    // The gesture was posted but a newer request owns the visible outcome.
    // The edge stays on the target: its own landing must not draw again.
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[1, 2], 2)];
        world.space = SpaceId(2);
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        toasts(&interaction).len(),
        1,
        "a superseded switch's landing stays deduped"
    );
}

#[test]
fn a_disabled_tiling_switch_draws_no_space_toast() {
    let (mut host, world, interaction) =
        toast_host(vec![single_display_with_strip(&[1, 2], 1)], SpaceId(1));
    land_space(&mut host);
    host.execute(EngineCommand::Toggle);
    interaction.toasts.borrow_mut().clear();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_strip(&[1, 2], 2)];
        world.space = SpaceId(2);
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert!(
        toasts(&interaction).is_empty(),
        "a paused tiling switch owes no Space Toast"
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
        slat_platform_api::legacy::ToastText::new("Space 2 / 2"),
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
    // The engine's last display focus is the second display when its landing
    // arrives; its strip lists a new Space.
    host.focus_guard.focus_display_id = Some(DisplayId("right".into()));
    {
        let mut world = world.borrow_mut();
        world.displays[1].spaces = Some(vec![
            slat_platform_api::legacy::SpaceInfo {
                id: SpaceId(8),
                kind: slat_platform_api::legacy::SpaceType::UserDesktop,
            },
            slat_platform_api::legacy::SpaceInfo {
                id: SpaceId(9),
                kind: slat_platform_api::legacy::SpaceType::UserDesktop,
            },
        ]);
        world.displays[1].current_space = Some(SpaceId(8));
        world.space = SpaceId(8);
    }
    host.spaces.switch_space(SpaceId(8));
    host.present_space_toast_on_space_changed();

    let shown = toasts(&interaction);
    assert_eq!(shown.len(), 1, "one Toast per landing: {shown:?}");
    assert_eq!(shown[0].0, DisplayId("right".into()));
    assert_eq!(
        shown[0].1,
        slat_platform_api::legacy::ToastText::new("Space 1 / 2"),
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

    // The display inventory cannot be read, so the event entry cannot name a
    // landing display: the switch never landed and must not be announced.
    world.borrow_mut().fail_displays = true;
    host.on_system_event(SystemEvent::SpaceChanged);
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
