//! Multi-display sync restore and starting-Space fallbacks.

use super::super::*;

/// Two displays show a Space each while a third, active display reports no
/// current Space. That is the half-read SkyLight case: the pass can still
/// traverse both Visible Spaces, but the active display cannot name the Space
/// to restore afterwards.
pub(crate) fn displays_with_an_active_display_reporting_no_current_space(
    left: SpaceId,
    right: SpaceId,
) -> Vec<DisplayInfo> {
    let mut displays = side_by_side_displays(left, right);
    displays[0].is_active = false;
    displays.push(DisplayInfo {
        id: DisplayId("active".into()),
        frame: Rect::new(2200.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(2200.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Active".into(),
        is_active: true,
    });
    displays
}

/// Reconciling every Visible Space adopts them in `BTreeMap` order, so the
/// model ends on whichever Space it visited last. When the active display
/// cannot name its current Space, that traversal residue must not become the
/// answer: the pass falls back to the current Space from before the traversal
/// (ADR-0032 constraint 1's boundary — no derived state without a fact behind
/// it). The active Space reader answers with Space 8 here, so only that
/// fallback can produce Space 7.
#[test]
fn multi_display_sync_restores_the_space_the_pass_started_on_when_the_active_display_reports_none()
{
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays =
        displays_with_an_active_display_reporting_no_current_space(SpaceId(7), SpaceId(8));
    host.start();
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(7)),
        "the Space from before the traversal is still Visible, so it must win \
         over both the last Space the traversal adopted and the active Space reader"
    );
    assert_eq!(
        world.borrow().backdrop_spaces.last(),
        Some(&Some(SpaceId(7))),
        "the backdrop must be presented on the restored Space, not the \
         traversal residue: {:?}",
        world.borrow().backdrop_spaces
    );
}

/// The active display's report is a live fact and outranks the current Space
/// from before the traversal, which is only a remembered position.
#[test]
fn multi_display_sync_prefers_the_active_display_space_over_the_starting_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    // The model sits on Space 8 while the active display shows Space 7.
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(7)),
        "the active display's current Space outranks the starting Space"
    );
}

/// When the starting Space is no longer Visible it is not a usable fallback;
/// the dedicated active-Space reader answers instead. It reports Space 10,
/// which is neither the starting Space nor the traversal residue.
#[test]
fn multi_display_sync_falls_back_to_the_active_space_reader_when_the_starting_space_is_gone() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays =
        displays_where_only_one_space_is_visible_and_the_active_display_reports_none(SpaceId(8));
    host.start();
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().space = SpaceId(10);

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(10)),
        "a starting Space that is no longer Visible hands the decision to the \
         active Space reader"
    );
}

/// With every source exhausted the pass leaves the model where it is and the
/// reader's own diagnostic records the failure instead of silently keeping the
/// traversal residue (ADR-0032 constraint 3).
#[test]
fn multi_display_sync_diagnoses_a_restore_with_no_readable_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays =
        displays_where_only_one_space_is_visible_and_the_active_display_reports_none(SpaceId(8));
    host.start();
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().fail_active_space = true;
    diagnostics.0.borrow_mut().clear();

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(8)),
        "no readable Space to restore leaves the model untouched"
    );
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "active Space unreadable")
            .count(),
        1,
        "the failed restore is diagnosed exactly once: {:?}",
        diagnostics.0.borrow()
    );
}
