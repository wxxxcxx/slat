use super::overlay_hit::{OverlayHitVerdict, classify_overlay_hit, unsettled_overlay_hit};
use super::panel_hit::{
    ExpectedHit, find_uncovered_rect, hit_is_settled, panel_read_settled, place_uncovered_handle,
    rects_overlap, retry_settled,
};
use super::slot_drag::slot_drag_fixture;
use super::slot_state::layout_transition_animation_from_config;
use super::tree_and_profiles::{
    effective_profile_ratios, persisted_profile_ratios, required_profile_ratios,
};
use crate::ProbeFailure;
use slat_core::DEFAULT_SLOT_RATIO;
use slat_platform_api::legacy::{ProcessId, Rect, SpaceId, Window, WindowId, WindowLayer};

#[test]
fn an_underlay_handle_never_lands_on_a_window_that_out_stacks_the_panel() {
    let bounds = Rect::new(0.0, 25.0, 1000.0, 700.0);
    // The left 600 pt are a Normal window; anything the scan returns has to
    // clear it, because a BelowNormal panel loses the hit test there.
    let covered = Rect::new(0.0, 25.0, 600.0, 700.0);
    let handle = find_uncovered_rect(bounds, 24.0, 18.0, &[covered], &[])
        .expect("the right half is uncovered");
    assert!(!rects_overlap(handle, covered), "{handle:?}");
    assert!(bounds.contains_rect(handle), "{handle:?}");
    assert!(handle.origin.x >= 600.0, "{handle:?}");
}

#[test]
fn a_second_handle_stays_clear_of_the_first() {
    let bounds = Rect::new(0.0, 0.0, 200.0, 200.0);
    let first = find_uncovered_rect(bounds, 24.0, 18.0, &[], &[]).expect("an empty frame");
    let second = find_uncovered_rect(bounds, 8.0, 64.0, &[], &[first]).expect("the frame is large");
    assert!(!rects_overlap(first, second), "{first:?} {second:?}");
}

#[test]
fn a_fully_covered_visible_frame_is_a_loud_failure_not_a_guess() {
    let bounds = Rect::new(0.0, 25.0, 400.0, 300.0);
    let covered = Rect::new(0.0, 0.0, 400.0, 400.0);
    assert_eq!(
        find_uncovered_rect(bounds, 24.0, 18.0, &[covered], &[]),
        None
    );
    let error = place_uncovered_handle(bounds, 24.0, 18.0, &[covered], &[], "Slot Drag Handle")
        .expect_err("a covered frame must fail, not guess a pixel");
    assert!(
        matches!(error, ProbeFailure::Failed(ref text) if text.contains("no uncovered pixel")),
        "{error:?}"
    );
}

#[test]
fn a_handle_larger_than_the_visible_frame_is_never_placed() {
    let bounds = Rect::new(0.0, 25.0, 10.0, 10.0);
    assert_eq!(find_uncovered_rect(bounds, 24.0, 18.0, &[], &[]), None);
}

#[test]
fn overlay_hit_expectation_is_direction_sensitive() {
    assert!(hit_is_settled(42, ExpectedHit::Panel, 42));
    assert!(!hit_is_settled(42, ExpectedHit::Panel, 7));

    assert!(hit_is_settled(42, ExpectedHit::AnythingElse, 7));
    assert!(hit_is_settled(42, ExpectedHit::AnythingElse, 0));
    assert!(!hit_is_settled(42, ExpectedHit::AnythingElse, 42));
}

#[test]
fn an_overlay_reported_off_screen_never_counts_as_settled() {
    assert!(!panel_read_settled(42, ExpectedHit::Panel, Some(false), 42));
    assert!(!panel_read_settled(
        42,
        ExpectedHit::AnythingElse,
        Some(false),
        7
    ));
}

#[test]
fn an_absent_or_onscreen_overlay_lets_the_hit_test_decide() {
    // `None` means the window is missing from the CoreGraphics list or the
    // list is unreadable; only an explicit `false` blocks the read.
    for onscreen in [None, Some(true)] {
        assert!(panel_read_settled(42, ExpectedHit::Panel, onscreen, 42));
        assert!(!panel_read_settled(42, ExpectedHit::Panel, onscreen, 7));
    }
}

#[test]
fn retry_returns_the_first_settled_observation_without_waiting() {
    let mut waits = 0;
    let settled = retry_settled(5, || Some("committed"), || waits += 1);
    assert_eq!(settled, Some("committed"));
    assert_eq!(waits, 0, "a settled first read must not pump the loop");
}

#[test]
fn retry_pumps_between_attempts_until_the_read_settles() {
    let mut polls = 0;
    let mut waits = 0;
    let settled = retry_settled(
        5,
        || {
            polls += 1;
            (polls == 3).then_some(polls)
        },
        || waits += 1,
    );
    assert_eq!(settled, Some(3));
    assert_eq!(polls, 3);
    assert_eq!(waits, 2, "one pump between each pair of attempts");
}

#[test]
fn retry_exhausts_its_budget_without_an_extra_wait() {
    let mut polls = 0;
    let mut waits = 0;
    let settled: Option<()> = retry_settled(
        4,
        || {
            polls += 1;
            None
        },
        || waits += 1,
    );
    assert_eq!(settled, None);
    assert_eq!(polls, 4);
    assert_eq!(waits, 3, "no pump after the final attempt");
}

#[test]
fn the_slot_drag_fixture_manages_only_the_first_three_helper_windows() {
    let window_ids = [WindowId(11), WindowId(12), WindowId(13), WindowId(14)];
    let fixture = slot_drag_fixture(&window_ids).unwrap();
    assert_eq!(fixture.tiled, &window_ids[..3]);
    assert_eq!(
        fixture.excluded,
        &[WindowId(14)],
        "the helper's Fixed Floating Window must be named, not silently dropped"
    );
}

#[test]
fn a_helper_with_only_three_windows_excludes_nothing() {
    let window_ids = [WindowId(11), WindowId(12), WindowId(13)];
    let fixture = slot_drag_fixture(&window_ids).unwrap();
    assert_eq!(fixture.tiled, &window_ids[..]);
    assert!(fixture.excluded.is_empty());
}

#[test]
fn a_slot_drag_fixture_rejects_a_helper_with_fewer_than_three_windows() {
    let error = slot_drag_fixture(&[WindowId(11), WindowId(12)]).unwrap_err();
    let message = format!("{error:?}");
    assert!(
        message.contains("needs three tiled helper windows"),
        "{message}"
    );
}

const DAEMON: ProcessId = ProcessId(4242);

fn window(id: u32, pid: i32, layer: WindowLayer) -> Window {
    Window {
        id: WindowId(id),
        pid: ProcessId(pid),
        app_name: None,
        layer,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: None,
    }
}

#[test]
fn a_daemon_non_normal_window_winning_the_hit_test_is_an_overlay() {
    let windows = [window(4, DAEMON.0, WindowLayer::Floating)];
    assert_eq!(
        classify_overlay_hit(4, &windows, DAEMON),
        OverlayHitVerdict::DaemonOverlay {
            window: windows[0].clone()
        }
    );
}

#[test]
fn a_helper_window_winning_the_hit_test_clears_the_assertion() {
    // The resident overlay is in the inventory, but it is not the window
    // the WindowServer says receives the mouse-down.
    let windows = [
        window(4, DAEMON.0, WindowLayer::Floating),
        window(7, 999, WindowLayer::Normal),
    ];
    assert_eq!(
        classify_overlay_hit(7, &windows, DAEMON),
        OverlayHitVerdict::Clear { hit: WindowId(7) }
    );
}

#[test]
fn a_daemon_normal_window_is_application_content_not_an_overlay() {
    let windows = [window(4, DAEMON.0, WindowLayer::Normal)];
    assert_eq!(
        classify_overlay_hit(4, &windows, DAEMON),
        OverlayHitVerdict::Clear { hit: WindowId(4) }
    );
}

#[test]
fn another_processes_floating_window_is_not_slats_overlay() {
    let windows = [window(9, 999, WindowLayer::Floating)];
    assert_eq!(
        classify_overlay_hit(9, &windows, DAEMON),
        OverlayHitVerdict::Clear { hit: WindowId(9) }
    );
}

#[test]
fn a_hit_test_window_missing_from_the_inventory_is_not_silently_clear() {
    let windows = [window(4, DAEMON.0, WindowLayer::Floating)];
    assert_eq!(
        classify_overlay_hit(99, &windows, DAEMON),
        OverlayHitVerdict::Unidentified { hit: 99 }
    );
}

#[test]
fn a_hit_test_with_no_window_is_not_silently_clear() {
    let windows = [window(4, DAEMON.0, WindowLayer::Floating)];
    assert_eq!(
        classify_overlay_hit(0, &windows, DAEMON),
        OverlayHitVerdict::NoHitTarget
    );
}

#[test]
fn an_unreadable_inventory_reports_a_read_failure_not_an_overlay() {
    let message = unsettled_overlay_hit(&Err("CoreGraphics window list is unavailable".into()));
    assert!(message.contains("inventory was unreadable"), "{message}");
    assert!(
        message.contains("CoreGraphics window list is unavailable"),
        "{message}"
    );
    assert!(!message.contains("daemon window"), "{message}");
}

#[test]
fn an_unidentified_hit_names_the_window_number() {
    let message = unsettled_overlay_hit(&Ok(OverlayHitVerdict::Unidentified { hit: 99 }));
    assert!(message.contains("#99"), "{message}");
}

#[test]
fn a_missing_hit_target_is_reported_as_no_evidence() {
    let message = unsettled_overlay_hit(&Ok(OverlayHitVerdict::NoHitTarget));
    assert!(message.contains("named no window"), "{message}");
}

/// The Slot Drag commit's expected presentation shape is derived from the
/// animation switch the daemon loaded: default on, an explicit off/on
/// overrides it, and an unreadable value is a failure rather than a silent
/// default. Both shapes must never be accepted at once.
#[test]
fn the_slot_drag_commit_shape_follows_the_configured_animation_switch() {
    let root = profile_root("transition-default");
    std::fs::write(root.join("config.toml"), "keys = []\n").unwrap();
    assert!(
        layout_transition_animation_from_config(&root).unwrap(),
        "an absent key is the documented default (on)"
    );
    std::fs::remove_dir_all(&root).ok();

    let root = profile_root("transition-off");
    std::fs::write(
        root.join("config.toml"),
        "layoutTransitionAnimation = false\nkeys = []\n",
    )
    .unwrap();
    assert!(
        !layout_transition_animation_from_config(&root).unwrap(),
        "an explicit off selects the instant write shape"
    );
    std::fs::remove_dir_all(&root).ok();

    let root = profile_root("transition-on");
    std::fs::write(
        root.join("config.toml"),
        "layoutTransitionAnimation = true\nkeys = []\n",
    )
    .unwrap();
    assert!(layout_transition_animation_from_config(&root).unwrap());
    std::fs::remove_dir_all(&root).ok();

    let root = profile_root("transition-bad");
    std::fs::write(
        root.join("config.toml"),
        "layoutTransitionAnimation = maybe\nkeys = []\n",
    )
    .unwrap();
    assert!(
        layout_transition_animation_from_config(&root).is_err(),
        "an unreadable switch must fail, never silently default"
    );
    std::fs::remove_dir_all(&root).ok();
}

fn profile_root(name: &str) -> std::path::PathBuf {
    let path =
        std::env::temp_dir().join(format!("slat-probe-profile-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("create profile test root");
    path
}

#[test]
fn a_missing_profile_store_is_the_default_profile_not_a_failure() {
    // The product never creates the store on its own; the probe must read
    // its absence as the default profile, which is what RM-INPUT-001 hit.
    let root = profile_root("missing");
    let space = SpaceId(7);
    assert_eq!(persisted_profile_ratios(&root, space).unwrap(), None);
    assert_eq!(
        effective_profile_ratios(&root, space, 3).unwrap(),
        vec![DEFAULT_SLOT_RATIO; 3]
    );
    let error = required_profile_ratios(&root, space, "seed").unwrap_err();
    assert!(
        format!("{error:?}").contains("no persisted profile"),
        "{error:?}"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_store_without_the_space_is_the_default_profile() {
    let root = profile_root("other-space");
    std::fs::write(root.join("profiles.json"), r#"{"spaces":{"1":[0.5]}}"#).unwrap();
    assert_eq!(persisted_profile_ratios(&root, SpaceId(7)).unwrap(), None);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_stored_profile_reads_back_its_ratios() {
    let root = profile_root("stored");
    std::fs::write(root.join("profiles.json"), r#"{"spaces":{"7":[0.4,0.6]}}"#).unwrap();
    assert_eq!(
        persisted_profile_ratios(&root, SpaceId(7)).unwrap(),
        Some(vec![0.4, 0.6])
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_undecodable_profile_store_is_unverified_not_an_observed_change() {
    let root = profile_root("undecodable");
    std::fs::write(root.join("profiles.json"), b"not json").unwrap();
    let error = persisted_profile_ratios(&root, SpaceId(7)).unwrap_err();
    assert!(matches!(error, ProbeFailure::Unverified(_)), "{error:?}");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_unreadable_profile_store_is_unverified_not_a_pass() {
    // A directory at the store path fails `read` with a non-NotFound error.
    let root = profile_root("unreadable");
    std::fs::create_dir(root.join("profiles.json")).unwrap();
    let error = persisted_profile_ratios(&root, SpaceId(7)).unwrap_err();
    assert!(
        matches!(error, ProbeFailure::Unverified(ref reason) if reason.contains("profiles.json")),
        "{error:?}"
    );
    std::fs::remove_dir_all(&root).ok();
}
