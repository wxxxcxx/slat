use super::filter::SizeKey;
use super::{
    LiveWindow, Window, WindowFilterOptions, WindowLimits, WindowSnapshot, contains_point,
};
use slat_core::{Point, ProcessId, Rect, Size, WindowId, WindowLayer};

#[test]
fn unknown_and_unbounded_limits_are_distinct_and_merge_fieldwise() {
    let unknown = WindowLimits::unknown();
    let partial = WindowLimits {
        min_width: Some(420.0),
        min_width_known: true,
        max_height: None,
        max_height_known: true,
        ..WindowLimits::unknown()
    };
    let merged = unknown.conservative_merge(partial);
    assert!(merged.min_width_known);
    assert_eq!(merged.min_width, Some(420.0));
    assert!(!merged.min_height_known);
    assert!(merged.max_height_known);
    assert_eq!(merged.max_height, None);

    let conservative = merged.conservative_merge(WindowLimits {
        min_width: Some(640.0),
        min_width_known: true,
        max_width: Some(900.0),
        max_width_known: true,
        ..WindowLimits::unknown()
    });
    assert_eq!(conservative.min_width, Some(640.0));
    assert_eq!(conservative.max_width, Some(900.0));
    assert!(!conservative.min_height_known);
}

fn window(id: u32, pid: i32, layer: WindowLayer, on_screen: bool, bounds: Option<Rect>) -> Window {
    Window {
        id: WindowId(id),
        pid: ProcessId(pid),
        app_name: Some("Synthetic".into()),
        layer,
        is_on_screen: on_screen,
        snapshot: Some(WindowSnapshot {
            alpha: 1.0,
            sharing_state: 1,
            raw_layer: layer.raw(),
        }),
        cg_bounds: bounds,
    }
}

#[test]
fn presets_keep_their_historical_meaning() {
    let all = WindowFilterOptions::all();
    assert!(!all.on_screen_only);
    assert!(!all.standard_windows_only);
    assert_eq!(all.minimum_size, None);
    assert!(all.excludes_own_process_windows);

    let standard = WindowFilterOptions::standard_visible();
    assert!(standard.on_screen_only);
    assert!(standard.standard_windows_only);
    assert_eq!(standard.minimum_size, Some(SizeKey::FLOOR_50));

    let wide = WindowFilterOptions::on_screen_any_window();
    assert!(wide.on_screen_only);
    assert!(!wide.standard_windows_only);
    assert_eq!(wide.minimum_size, standard.minimum_size);
}

#[test]
fn unknown_size_fails_the_floor_instead_of_being_excused() {
    let filter = WindowFilterOptions::on_screen_any_window();
    let candidate = window(1, 999, WindowLayer::Normal, true, None);
    assert!(!filter.allows(&candidate, ProcessId(1), None, None));
}

#[test]
fn cg_bounds_win_over_the_accessibility_frame() {
    let filter = WindowFilterOptions::on_screen_any_window();
    let strip = window(
        1,
        999,
        WindowLayer::Normal,
        true,
        Some(Rect::new(0.0, 0.0, 1470.0, 32.0)),
    );
    assert!(!filter.allows(
        &strip,
        ProcessId(1),
        None,
        Some(Rect::new(0.0, 0.0, 1470.0, 923.0)),
    ));
}

#[test]
fn accessibility_frame_is_only_a_fallback_for_missing_cg_bounds() {
    let filter = WindowFilterOptions::on_screen_any_window();
    let no_bounds = window(1, 999, WindowLayer::Normal, true, None);
    assert!(filter.allows(
        &no_bounds,
        ProcessId(1),
        None,
        Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
    ));
}

#[test]
fn own_process_and_offscreen_windows_are_filtered_by_default() {
    let filter = WindowFilterOptions::standard_visible();
    let own = window(
        1,
        42,
        WindowLayer::Normal,
        true,
        Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
    );
    assert!(!filter.allows(&own, ProcessId(42), Some(true), None));

    let offscreen = window(
        2,
        99,
        WindowLayer::Normal,
        false,
        Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
    );
    assert!(!filter.allows(&offscreen, ProcessId(42), Some(true), None));
}

#[test]
fn metadata_prefilter_rejects_cheap_failures_without_ax() {
    let filter = WindowFilterOptions::standard_visible();
    let strip = window(
        1,
        999,
        WindowLayer::Normal,
        true,
        Some(Rect::new(0.0, 0.0, 1470.0, 32.0)),
    );
    assert!(!filter.allows_metadata(&strip, ProcessId(1)));

    let unknown = window(2, 999, WindowLayer::Normal, true, None);
    assert!(filter.allows_metadata(&unknown, ProcessId(1)));
}

#[test]
fn an_unreadable_subrole_falls_back_to_the_normal_layer() {
    let filter = WindowFilterOptions::standard_visible();
    let normal = window(
        1,
        99,
        WindowLayer::Normal,
        true,
        Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
    );
    let panel = window(
        2,
        99,
        WindowLayer::Floating,
        true,
        Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
    );
    assert!(filter.allows(&normal, ProcessId(42), None, None));
    assert!(!filter.allows(&panel, ProcessId(42), None, None));
}

#[test]
fn layer_order_hit_testing_keeps_the_input_front_to_back_order() {
    let front = Rect::new(100.0, 100.0, 300.0, 200.0);
    let back = Rect::new(50.0, 50.0, 500.0, 400.0);
    let point = Point::new(250.0, 220.0);
    assert!(contains_point(front, point));
    assert!(contains_point(back, point));

    let windows = [
        window(11, 999, WindowLayer::Normal, true, Some(front)),
        window(12, 999, WindowLayer::Normal, true, Some(back)),
    ];
    let order: Vec<_> = windows
        .iter()
        .filter_map(|window| {
            window
                .cg_bounds
                .filter(|bounds| contains_point(*bounds, point))
                .map(|_| window.id)
        })
        .collect();
    assert_eq!(order, [WindowId(11), WindowId(12)]);
}

#[test]
fn limits_clamp_each_axis_independently() {
    let limits =
        WindowLimits::from_sizes(Some(Size::new(300.0, 200.0)), Some(Size::new(800.0, 600.0)));
    assert_eq!(limits.min_width, Some(300.0));
    assert_eq!(limits.max_height, Some(600.0));
}

#[test]
fn limits_from_sizes_with_no_facts_stay_unknown() {
    let limits = WindowLimits::from_sizes(None, None);
    assert!(!limits.min_width_known);
    assert!(!limits.min_height_known);
    assert!(!limits.max_width_known);
    assert!(!limits.max_height_known);
    assert_eq!(limits, WindowLimits::unknown());

    let fallback = WindowLimits::from_sizes(Some(Size::new(626.0, 469.0)), None);
    let merged = limits.merge_fallback(fallback);
    assert_eq!(merged.min_size(), Some(Size::new(626.0, 469.0)));
    assert!(!merged.max_width_known);
    assert!(!merged.max_height_known);
}

#[test]
fn live_window_exposes_facts_without_system_handles() {
    let live = LiveWindow {
        window: window(
            7,
            8,
            WindowLayer::Normal,
            true,
            Some(Rect::new(1.0, 2.0, 3.0, 4.0)),
        ),
        frame: Some(Rect::new(10.0, 20.0, 300.0, 400.0)),
        title: None,
        subrole: Some("standard".into()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    };
    assert_eq!(live.id(), WindowId(7));
    assert_eq!(live.app_name(), Some("Synthetic"));
    assert_eq!(live.layer(), WindowLayer::Normal);
}

#[test]
fn inactive_space_offscreen_window_is_writable_ignoring_on_screen() {
    let mut live = LiveWindow {
        window: window(
            8,
            9,
            WindowLayer::Normal,
            false,
            Some(Rect::new(1.0, 2.0, 3.0, 4.0)),
        ),
        frame: Some(Rect::new(10.0, 20.0, 300.0, 400.0)),
        title: None,
        subrole: Some(["AX", "StandardWindow"].concat()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    };
    assert!(!live.is_layout_writable());
    assert!(live.is_layout_writable_ignoring_on_screen());

    live.is_minimized = true;
    assert!(!live.is_layout_writable_ignoring_on_screen());
    live.is_minimized = false;

    live.is_full_screen = true;
    assert!(!live.is_layout_writable_ignoring_on_screen());
    live.is_full_screen = false;

    live.is_hidden = true;
    assert!(!live.is_layout_writable_ignoring_on_screen());
}
