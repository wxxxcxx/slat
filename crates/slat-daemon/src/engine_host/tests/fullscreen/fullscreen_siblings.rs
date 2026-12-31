//! A fullscreen display and the tiled sibling that shares the engine.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;

/// Checkbox 1 + 2: a window on the fullscreen Space joins no chain and no
/// floating layer, and the sibling display's own window is still adopted and
/// laid out on the sibling display's `visibleFrame`.
///
/// The fullscreen window deliberately does *not* report the per-window
/// full-screen flag: the Space's own kind is what must keep it out, so this
/// test fails if the adoption rule only leaned on `is_full_screen`.
#[test]
fn a_fullscreen_sibling_still_tiles_the_other_display() {
    let tiled = WindowId(51);
    let fullscreen = WindowId(52);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = displays_with_a_fullscreen_sibling();
    let fullscreen_window = window_on_display(&displays[1], fullscreen);
    let tiled_window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![tiled_window.clone(), fullscreen_window.clone()];
    record_frames(&world, &tiled_window);
    record_frames(&world, &fullscreen_window);
    world.borrow_mut().spaces =
        HashMap::from([(tiled, vec![SpaceId(1)]), (fullscreen, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays.clone();
    // The platform enumerates by CG bounds, not by Space ownership (§2.1).
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    let fullscreen_frame_before = world.borrow().frames[&fullscreen];

    host.start();

    assert_eq!(
        host.spaces.window_space(legacy_surface_to_logical(tiled)),
        Some(SpaceId(1)),
        "the sibling display's user desktop still adopts its window"
    );
    assert_eq!(
        host.spaces
            .window_space(legacy_surface_to_logical(fullscreen)),
        None,
        "a window on a native fullscreen Space is never managed (§6.2)"
    );
    assert!(
        !host.spaces.known_spaces().into_iter().any(|space| host
            .spaces
            .contains_window_in_space(space, legacy_surface_to_logical(fullscreen))),
        "the fullscreen window appears in no chain and no floating layer"
    );
    let tiled_frame = world.borrow().frames[&tiled];
    assert!(
        frame_contains_point(
            displays[0].visible_frame,
            Point::new(tiled_frame.origin.x + 1.0, tiled_frame.origin.y + 1.0)
        ),
        "the sibling window is laid out inside the left display: {tiled_frame:?}"
    );
    assert_eq!(
        world.borrow().frames[&fullscreen],
        fullscreen_frame_before,
        "Slat writes no geometry for a fullscreen window it does not manage"
    );
    assert!(
        !diagnostics.0.borrow().iter().any(|event| {
            event.message == "window on a Space that is not visible"
                && event.fields.get("window") == Some(&fullscreen.0.to_string())
        }),
        "a window on a native fullscreen Space is excluded by design, not \
         diagnosed as an unmanaged window on every pass: {:?}",
        diagnostics.0.borrow()
    );
}

/// Checkbox 3: one display entering native fullscreen does not pause the
/// engine. Pause still comes only from the user switch or Stage Manager (Q8).
#[test]
fn one_display_in_fullscreen_does_not_pause_the_engine() {
    let (mut host, world, _) = host_with_state();
    let displays = displays_with_a_fullscreen_sibling();
    let window = window_on_display(&displays[0], WindowId(53));
    world.borrow_mut().windows = vec![window.clone()];
    record_frames(&world, &window);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(53), vec![SpaceId(1)]);
    world.borrow_mut().displays = displays;

    host.start();

    assert_eq!(
        host.facts.pause_reason(),
        None,
        "a fullscreen Space is a per-display fact, not a global pause (Q8)"
    );
    assert!(
        host.facts.effective_tiling_enabled(),
        "the engine keeps tiling the sibling display"
    );
}

/// Checkbox 6: a fullscreen Space appearing or disappearing only changes that
/// display's Space strip and `alt+N` resolution. Leaving full screen re-adopts
/// the window by the existing unbind/rebind rule, and no sibling is disturbed.
#[test]
fn leaving_fullscreen_readopts_the_window_and_leaves_the_sibling_alone() {
    let tiled = WindowId(61);
    let returning = WindowId(62);
    let (mut host, world, _) = host_with_state();
    let mut displays = displays_with_a_fullscreen_sibling();
    let mut returning_window = window_on_display(&displays[1], returning);
    returning_window.is_full_screen = true;
    let tiled_window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![tiled_window.clone(), returning_window.clone()];
    record_frames(&world, &tiled_window);
    record_frames(&world, &returning_window);
    world.borrow_mut().spaces =
        HashMap::from([(tiled, vec![SpaceId(1)]), (returning, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays.clone();
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.spaces
            .window_space(legacy_surface_to_logical(returning)),
        None
    );
    assert_eq!(
        host.spaces.window_space(legacy_surface_to_logical(tiled)),
        Some(SpaceId(1))
    );
    // The fullscreen Space is a real entry in the display's own strip, so it
    // is a real `alt+N` step. The Space ids interleave, so index 2 on the
    // right display is the fullscreen Space, not "id 2".
    assert_eq!(
        slat_platform_api::legacy::space_at_index(&displays[1], 2),
        Some(SpaceId(2)),
        "the fullscreen Space stays in the strip while it exists"
    );

    // The user leaves full screen: the window returns to the right display's
    // user desktop (Space 1), and the right display shows Space 1 again.
    world.borrow_mut().windows[1].is_full_screen = false;
    world
        .borrow_mut()
        .spaces
        .insert(returning, vec![SpaceId(1)]);
    displays[1].current_space = Some(SpaceId(1));
    displays[1].spaces = Some(vec![SpaceInfo {
        id: SpaceId(1),
        kind: SpaceType::UserDesktop,
    }]);
    world.borrow_mut().displays = displays;
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces
            .window_space(legacy_surface_to_logical(returning)),
        Some(SpaceId(1)),
        "leaving full screen re-adopts the window by the existing rule (§4.2)"
    );
    assert_eq!(
        host.spaces.window_space(legacy_surface_to_logical(tiled)),
        Some(SpaceId(1)),
        "the sibling display's window is untouched by the transition"
    );
    // Leaving full screen may move focus; what it must never do is leave the
    // Focus Owner naming a window outside every Known Space.
    let owner = host.focus_owner();
    assert!(
        match owner {
            FocusOwner::None => true,
            FocusOwner::Tiling(window) | FocusOwner::Floating(window) => host
                .spaces
                .known_spaces()
                .into_iter()
                .any(|space| host.spaces.contains_window_in_space(space, window)),
        },
        "the transition never strands the Focus Owner outside every Known Space: {owner:?}"
    );
}

/// A fullscreen Space the *active* display shows must not become the engine's
/// current Space when the pass restores it afterwards: the engine keeps a
/// Owned Space (spec §6.4), even though the active display is the fullscreen
/// one. The model starts on Space 8 — a Visible but fullscreen Space — which is
/// exactly the residue a naive "active display wins" restore would keep.
#[test]
fn a_fullscreen_active_display_never_becomes_the_engine_current_space() {
    let tiled = WindowId(71);
    let (mut host, world, _) = host_with_state();
    let mut displays = displays_with_a_fullscreen_sibling();
    // Make the fullscreen display the active one: the trap this test targets.
    displays[0].is_active = false;
    displays[1].is_active = true;
    let window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![window.clone()];
    record_frames(&world, &window);
    world.borrow_mut().spaces.insert(tiled, vec![SpaceId(1)]);
    world.borrow_mut().displays = displays.clone();
    // The active-Space reader reports the fullscreen Space, the way a reader
    // that only looks at the frontmost display would. It must not be adopted.
    world.borrow_mut().space = SpaceId(2);
    host.start();
    // Sit the model on the fullscreen Space, as a traversal or a previous
    // focus could have left it.
    host.spaces.ensure_space(SpaceId(2));
    host.spaces.switch_space(SpaceId(2));

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(1)),
        "the engine leaves the fullscreen Space for a Managed one"
    );
    assert_eq!(
        host.spaces.window_space(legacy_surface_to_logical(tiled)),
        Some(SpaceId(1))
    );
}
