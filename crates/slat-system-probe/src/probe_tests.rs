use super::*;

fn window_record(id: u32, pid: i32, layer: slat_platform_api::legacy::WindowLayer) -> Window {
    Window {
        id: WindowId(id),
        pid: ProcessId(pid),
        app_name: Some("SlatSystemProbe".into()),
        layer,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(Rect::new(10.0, 10.0, 400.0, 300.0)),
    }
}

fn live_window(id: u32, pid: i32, title: Option<&str>) -> slat_platform_api::legacy::LiveWindow {
    slat_platform_api::legacy::LiveWindow {
        window: window_record(id, pid, slat_platform_api::legacy::WindowLayer::Normal),
        frame: Some(Rect::new(10.0, 10.0, 400.0, 300.0)),
        title: title.map(str::to_string),
        subrole: None,
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    }
}

#[test]
fn helper_identity_does_not_need_the_ax_generation() {
    let helper = ProcessId(4242);
    let windows = vec![
        window_record(7, 4242, slat_platform_api::legacy::WindowLayer::Normal),
        window_record(8, 4242, slat_platform_api::legacy::WindowLayer::Normal),
    ];
    let window = verify_helper_window_identity(&windows, WindowId(7), helper)
        .expect("the WindowServer record names the helper");
    assert_eq!(window.id, WindowId(7));
    assert_eq!(window.pid, helper);

    let other_process = vec![window_record(
        7,
        9999,
        slat_platform_api::legacy::WindowLayer::Normal,
    )];
    let message = verify_helper_window_identity(&other_process, WindowId(7), helper)
        .expect_err("another process's record is not the helper");
    assert!(
        matches!(message, ProbeFailure::Failed(ref text) if text.contains("not helper pid")),
        "{message:?}"
    );

    let mut offscreen = window_record(7, 4242, slat_platform_api::legacy::WindowLayer::Normal);
    offscreen.is_on_screen = false;
    let message = verify_helper_window_identity(&[offscreen], WindowId(7), helper)
        .expect_err("an off-screen record cannot prove the surface half");
    assert!(
        matches!(message, ProbeFailure::Failed(ref text) if text.contains("not marked on screen")),
        "{message:?}"
    );
}

#[test]
fn a_snapshot_that_never_published_leaves_the_title_unverified() {
    let verdict = classify_live_window(
        WindowId(7),
        ProcessId(4242),
        Err(
            "window facts stayed unreadable after 40 pumped attempts; last read: \
             AX window snapshot is warming is unavailable"
                .into(),
        ),
    );
    assert!(
        matches!(verdict, AxFactVerdict::Unverified(ref reason) if reason.contains("warming")),
        "{verdict:?}"
    );
    let verdict =
        classify_live_window(WindowId(7), ProcessId(4242), Ok(live_window(7, 4242, None)));
    assert!(
        matches!(verdict, AxFactVerdict::Unverified(ref reason) if reason.contains("no AXTitle")),
        "{verdict:?}"
    );
}

#[test]
fn a_published_title_that_contradicts_the_helper_is_a_mismatch() {
    let verdict = classify_live_window(
        WindowId(7),
        ProcessId(4242),
        Ok(live_window(7, 4242, Some("Terminal"))),
    );
    assert!(
        matches!(verdict, AxFactVerdict::Mismatch(ref reason) if reason.contains("helper title mismatch")),
        "{verdict:?}"
    );

    let verdict = classify_live_window(
        WindowId(7),
        ProcessId(4242),
        Ok(live_window(7, 9999, Some("Slat System Probe 1"))),
    );
    assert!(
        matches!(verdict, AxFactVerdict::Mismatch(ref reason) if reason.contains("not helper pid")),
        "{verdict:?}"
    );
}

#[test]
fn the_helper_marker_title_verifies_the_ax_half() {
    let verdict = classify_live_window(
        WindowId(7),
        ProcessId(4242),
        Ok(live_window(7, 4242, Some("Slat System Probe 1"))),
    );
    assert_eq!(
        verdict,
        AxFactVerdict::Verified("Slat System Probe 1".into())
    );
}

#[test]
fn the_tall_restore_helper_is_opt_in_and_slot_drag_relaxes_every_limit() {
    // Default fixture: only the third window carries the 550pt app-clamp
    // minimum `RM-RESTORE-001` needs, and the 900x700 maximum stays.
    assert_eq!(helper_window_limits(1, false), (200.0, 900.0, 700.0));
    assert_eq!(helper_window_limits(2, false), (200.0, 900.0, 700.0));
    assert_eq!(helper_window_limits(3, false), (550.0, 900.0, 700.0));

    // Slot Drag: all three helpers must be Normal in the default chain,
    // whose first Slot is the full visible height and wider than 900pt.
    for index in 1..=3 {
        assert_eq!(
            helper_window_limits(index, true),
            (200.0, SLOT_DRAG_MAX_SIZE, SLOT_DRAG_MAX_SIZE)
        );
    }
    const {
        assert!(
            SLOT_DRAG_MAX_SIZE >= 1179.0,
            "the Slot Drag maximum must exceed the first Slot's width"
        );
        assert!(
            SLOT_DRAG_MAX_SIZE >= 993.0,
            "the Slot Drag maximum must exceed the first Slot's height"
        );
    }
}

#[test]
fn case_ids_are_unique_and_parse_back_to_the_same_case() {
    let ids = ProbeCase::ALL.map(ProbeCase::id);
    let unique: BTreeSet<_> = ids.into_iter().collect();
    assert_eq!(unique.len(), ProbeCase::ALL.len());
    for case in ProbeCase::ALL {
        assert_eq!(ProbeCase::parse(case.id()), Some(case));
    }
}

#[test]
fn json_arguments_select_one_case_without_changing_legacy_defaults() {
    let arguments = [
        "probe".into(),
        "--case".into(),
        "RM-AX-001".into(),
        "--json".into(),
    ];
    let options = parse_probe_options(&arguments).expect("parse probe arguments");
    assert_eq!(options.case, Some(ProbeCase::Ax));
    assert!(options.json);
    assert!(!options.list);
}

#[test]
fn unknown_arguments_fail_closed() {
    let result = parse_probe_options(&["probe".into(), "--case".into(), "RM-X-999".into()]);
    assert_eq!(
        result.expect_err("unknown case must fail"),
        "unknown regression case: RM-X-999"
    );
}

#[test]
fn native_pass_through_overlay_detector_ignores_normal_windows_and_other_pids() {
    use slat_platform_api::legacy::WindowLayer;

    let daemon = slat_platform_api::legacy::ProcessId(4242);
    let overlay_rect = Rect::new(100.0, 100.0, 40.0, 40.0);
    let window = |id, pid, layer, bounds| slat_platform_api::legacy::Window {
        id: WindowId(id),
        pid: slat_platform_api::legacy::ProcessId(pid),
        app_name: None,
        layer,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(bounds),
    };
    let windows = vec![
        window(1, 4242, WindowLayer::Normal, overlay_rect),
        window(2, 9999, WindowLayer::Floating, overlay_rect),
        window(
            3,
            4242,
            WindowLayer::Floating,
            Rect::new(500.0, 500.0, 10.0, 10.0),
        ),
        window(4, 4242, WindowLayer::Floating, overlay_rect),
    ];

    assert_eq!(
        interaction_probes::daemon_overlays_at(&windows, daemon, Point::new(120.0, 120.0)),
        vec![WindowId(4)],
        "only a daemon-owned, on-screen, non-normal window containing the point is an overlay"
    );
}

#[test]
fn launch_registration_scope_accepts_windows_listed_on_the_active_space() {
    let scope = launch_registration_scope(
        Some(SpaceId(1)),
        &[
            (WindowId(7), Some(vec![SpaceId(1)])),
            (WindowId(8), Some(vec![SpaceId(1), SpaceId(2)])),
        ],
    );
    assert_eq!(
        scope,
        LaunchRegistrationScope::Observable {
            active_space: SpaceId(1)
        }
    );
}

#[test]
fn launch_registration_scope_names_windows_that_live_on_another_space() {
    // The RM-EVT-001 failure: a helper launched while a fullscreen Space is
    // active keeps its windows on the user desktop, and `AXWindows` only
    // enumerates the active Space (ADR-0034).
    let scope = launch_registration_scope(
        Some(SpaceId(6162)),
        &[
            (WindowId(7), Some(vec![SpaceId(1)])),
            (WindowId(8), Some(vec![SpaceId(1)])),
        ],
    );
    assert_eq!(
        scope,
        LaunchRegistrationScope::Elsewhere {
            active_space: SpaceId(6162),
            windows_elsewhere: vec![
                (WindowId(7), vec![SpaceId(1)]),
                (WindowId(8), vec![SpaceId(1)]),
            ],
        }
    );
}

#[test]
fn launch_registration_scope_does_not_read_empty_membership_as_elsewhere() {
    // An empty list is not proof the window is elsewhere; the desktop
    // readers apply the same rule before reporting a Space mismatch.
    let scope = launch_registration_scope(Some(SpaceId(1)), &[(WindowId(7), Some(Vec::new()))]);
    assert_eq!(
        scope,
        LaunchRegistrationScope::Observable {
            active_space: SpaceId(1)
        }
    );
}

#[test]
fn launch_registration_scope_is_unreadable_without_the_facts_it_needs() {
    assert_eq!(
        launch_registration_scope(None, &[(WindowId(7), Some(vec![SpaceId(1)]))]),
        LaunchRegistrationScope::Unreadable {
            reason: "SkyLight reported no active Space".into()
        }
    );
    match launch_registration_scope(Some(SpaceId(1)), &[(WindowId(7), None)]) {
        LaunchRegistrationScope::Unreadable { reason } => {
            assert!(reason.contains("#7"), "{reason}");
        }
        other => panic!("expected Unreadable, got {other:?}"),
    }
}

#[test]
fn launch_registration_scope_message_lists_each_window_and_its_spaces() {
    assert_eq!(
        describe_windows(&[
            (WindowId(7), vec![SpaceId(1)]),
            (WindowId(8), vec![SpaceId(1), SpaceId(3987)]),
        ]),
        "#7 in Spaces [1], #8 in Spaces [1,3987]"
    );
}
