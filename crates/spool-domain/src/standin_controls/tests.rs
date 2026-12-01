use super::{
    ControlAvailability, StandInControl, StandInControlMenuAction, standin_control_band,
    standin_control_cluster, standin_control_menu_layout, standin_control_plateau_size,
};
use crate::presentation::StandInControlsPresentationSpec;
use crate::{Rect, Size};

fn standin(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(x, y, width, height)
}

#[test]
fn band_starts_at_the_standin_top_left_and_clamps_to_small_bounds() {
    let spec = StandInControlsPresentationSpec::default();
    assert_eq!(
        standin_control_band(standin(100.0, 50.0, 400.0, 300.0), &spec),
        Some(Rect::new(100.0, 50.0, 120.0, 44.0))
    );
    // A stand-in narrower than the band still gets a clamped band: the
    // snapshot's own lights are at the top left, so the band must always
    // cover part of it.
    assert_eq!(
        standin_control_band(standin(0.0, 0.0, 60.0, 20.0), &spec),
        Some(Rect::new(0.0, 0.0, 60.0, 20.0))
    );
    assert_eq!(
        standin_control_band(standin(0.0, 0.0, 0.0, 20.0), &spec),
        None
    );
}

#[test]
fn band_follows_the_configuration_switches() {
    let no_blur = StandInControlsPresentationSpec {
        blur: false,
        ..StandInControlsPresentationSpec::default()
    };
    assert_eq!(
        standin_control_band(standin(0.0, 0.0, 400.0, 300.0), &no_blur),
        None
    );
    let spec = StandInControlsPresentationSpec {
        enabled: false,
        ..StandInControlsPresentationSpec::default()
    };
    assert_eq!(
        standin_control_band(standin(0.0, 0.0, 400.0, 300.0), &spec),
        None
    );
}

#[test]
fn the_veil_plateau_covers_the_cluster_hit_envelope() {
    let spec = StandInControlsPresentationSpec::default();
    // Three 14pt buttons at 9pt inset with 9pt gaps, plus the 4pt hit
    // padding on the outer edge: 9 + 3*14 + 2*9 + 4 = 73 by 9 + 14 + 4.
    assert_eq!(standin_control_plateau_size(&spec), Size::new(73.0, 27.0));

    let larger = StandInControlsPresentationSpec {
        button_diameter: 16.0,
        button_gap: 10.0,
        leading_inset: 12.0,
        top_inset: 11.0,
        button_hit_padding: 5.0,
        ..StandInControlsPresentationSpec::default()
    };
    assert_eq!(
        standin_control_plateau_size(&larger),
        Size::new(12.0 + 3.0 * 16.0 + 2.0 * 10.0 + 5.0, 11.0 + 16.0 + 5.0)
    );
}

#[test]
fn cluster_lays_out_native_sized_buttons_left_aligned() {
    let spec = StandInControlsPresentationSpec::default();
    let layout = standin_control_cluster(
        standin(100.0, 50.0, 400.0, 300.0),
        &StandInControl::ALL,
        &spec,
    )
    .expect("a full-size stand-in shows controls");

    assert_eq!(
        layout.buttons,
        vec![
            (StandInControl::Close, Rect::new(109.0, 59.0, 14.0, 14.0)),
            (
                StandInControl::Minimize,
                Rect::new(109.0 + 23.0, 59.0, 14.0, 14.0)
            ),
            (
                StandInControl::Fullscreen,
                Rect::new(109.0 + 46.0, 59.0, 14.0, 14.0)
            ),
        ]
    );
    // Hit rects extend by the configured padding on every side, which also
    // keeps adjacent targets from overlapping (23pt pitch vs 22pt target).
    assert_eq!(
        layout.hit_rect(StandInControl::Close),
        Some(Rect::new(105.0, 55.0, 22.0, 22.0))
    );
    for pair in layout.hit_rects.windows(2) {
        let left = pair[0].1;
        let right = pair[1].1;
        assert!(left.origin.x + left.size.width <= right.origin.x);
    }
    assert_eq!(layout.menu_origin, Some(crate::Point::new(155.0, 77.0)));
}

#[test]
fn missing_controls_do_not_leave_gaps() {
    let spec = StandInControlsPresentationSpec::default();
    let layout = standin_control_cluster(
        standin(0.0, 0.0, 400.0, 300.0),
        &[StandInControl::Close, StandInControl::Minimize],
        &spec,
    )
    .expect("controls fit");
    assert_eq!(layout.buttons.len(), 2);
    assert_eq!(
        layout.button(StandInControl::Minimize),
        Some(Rect::new(9.0 + 23.0, 9.0, 14.0, 14.0))
    );
    assert_eq!(layout.menu_origin, None, "no green button, no menu anchor");

    let only_close = standin_control_cluster(
        standin(0.0, 0.0, 400.0, 300.0),
        &[StandInControl::Close],
        &spec,
    )
    .expect("close fits");
    assert_eq!(only_close.buttons.len(), 1);
    assert_eq!(
        only_close.button(StandInControl::Close),
        Some(Rect::new(9.0, 9.0, 14.0, 14.0))
    );
}

#[test]
fn tiny_standins_keep_the_band_but_lose_the_cluster() {
    let spec = StandInControlsPresentationSpec::default();
    let tiny = standin(0.0, 0.0, spec.minimum_standin_width - 1.0, 300.0);
    assert_eq!(
        standin_control_cluster(tiny, &StandInControl::ALL, &spec),
        None
    );
    assert!(standin_control_band(tiny, &spec).is_some());

    let short = standin(0.0, 0.0, 400.0, spec.minimum_standin_height - 1.0);
    assert_eq!(
        standin_control_cluster(short, &StandInControl::ALL, &spec),
        None
    );
    assert!(standin_control_band(short, &spec).is_some());
}

#[test]
fn cluster_is_absent_when_controls_are_disabled() {
    let spec = StandInControlsPresentationSpec {
        enabled: false,
        ..StandInControlsPresentationSpec::default()
    };
    assert_eq!(
        standin_control_cluster(standin(0.0, 0.0, 400.0, 300.0), &StandInControl::ALL, &spec),
        None
    );
}

#[test]
fn the_menu_opens_below_the_green_control_and_flips_above_at_the_bottom_edge() {
    let spec = StandInControlsPresentationSpec::default();
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let standin_rect = standin(100.0, 50.0, 400.0, 300.0);
    let cluster =
        standin_control_cluster(standin_rect, &StandInControl::ALL, &spec).expect("cluster");
    let layout = standin_control_menu_layout(&cluster, 1, screen, &spec)
        .expect("a green control anchors the menu");
    assert_eq!(layout.rect, Rect::new(155.0, 77.0, 180.0, 24.0));
    assert_eq!(layout.item_at(crate::Point::new(200.0, 90.0)), Some(0));
    assert_eq!(layout.item_at(crate::Point::new(200.0, 150.0)), None);

    // A stand-in near the bottom edge has no room below the green control,
    // so the menu flips above it instead of running off the screen.
    let low = standin(100.0, 770.0, 400.0, 300.0);
    let cluster = standin_control_cluster(low, &StandInControl::ALL, &spec).expect("cluster");
    let layout = standin_control_menu_layout(&cluster, 1, screen, &spec).expect("menu");
    assert_eq!(layout.rect, Rect::new(155.0, 751.0, 180.0, 24.0));
}

#[test]
fn the_menu_clamps_into_the_screen_on_both_axes_and_stacks_its_rows() {
    let spec = StandInControlsPresentationSpec::default();
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let standin_rect = standin(900.0, 790.0, 400.0, 300.0);
    let cluster =
        standin_control_cluster(standin_rect, &StandInControl::ALL, &spec).expect("cluster");
    let layout = standin_control_menu_layout(&cluster, 2, screen, &spec).expect("menu");
    assert_eq!(
        layout.rect,
        Rect::new(820.0, 747.0, 180.0, 48.0),
        "the menu stays inside the screen's right and bottom edges"
    );
    assert_eq!(layout.item_rects.len(), 2);
    assert_eq!(layout.item_rects[0], Rect::new(820.0, 747.0, 180.0, 24.0));
    assert_eq!(layout.item_rects[1], Rect::new(820.0, 771.0, 180.0, 24.0));
    assert_eq!(layout.item_at(crate::Point::new(850.0, 755.0)), Some(0));
    assert_eq!(layout.item_at(crate::Point::new(850.0, 780.0)), Some(1));
}

#[test]
fn no_green_control_means_no_menu_and_an_empty_menu_has_no_layout() {
    let spec = StandInControlsPresentationSpec::default();
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let standin_rect = standin(0.0, 0.0, 400.0, 300.0);
    let cluster = standin_control_cluster(
        standin_rect,
        &[StandInControl::Close, StandInControl::Minimize],
        &spec,
    )
    .expect("cluster");
    assert_eq!(
        standin_control_menu_layout(&cluster, 1, screen, &spec),
        None
    );

    let cluster =
        standin_control_cluster(standin_rect, &StandInControl::ALL, &spec).expect("cluster");
    assert_eq!(
        standin_control_menu_layout(&cluster, 0, screen, &spec),
        None
    );
}

#[test]
fn the_v1_menu_has_one_fullscreen_entry() {
    assert_eq!(
        StandInControlMenuAction::ALL,
        [StandInControlMenuAction::Fullscreen]
    );
    assert_eq!(StandInControlMenuAction::Fullscreen.title(), "进入全屏");
    assert_eq!(
        StandInControlMenuAction::Fullscreen.control(),
        StandInControl::Fullscreen
    );
}

#[test]
fn availability_must_be_present_and_enabled_to_be_actionable() {
    assert!(ControlAvailability::available().is_actionable());
    assert!(!ControlAvailability::disabled().is_actionable());
    assert!(!ControlAvailability::missing().is_actionable());
}
