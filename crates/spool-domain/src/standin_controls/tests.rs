use super::{
    ControlAvailability, StandInControl, standin_control_band, standin_control_cluster,
    standin_control_plateau_size,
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
    // Three 14pt system-sized buttons inset 9pt with 9pt gaps, plus the 4pt
    // hit padding on the outer edge: 9 + 3*14 + 2*9 + 4 = 73. The row is
    // centred in the 44pt band, so the hit envelope runs to
    // (44 - 14)/2 + 14 + 4 = 33pt.
    assert_eq!(standin_control_plateau_size(&spec), Size::new(73.0, 33.0));

    let larger = StandInControlsPresentationSpec {
        button_diameter: 16.0,
        button_gap: 10.0,
        leading_inset: 12.0,
        button_hit_padding: 5.0,
        ..StandInControlsPresentationSpec::default()
    };
    assert_eq!(
        standin_control_plateau_size(&larger),
        Size::new(12.0 + 3.0 * 16.0 + 2.0 * 10.0 + 5.0, 14.0 + 16.0 + 5.0)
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

    // The system row: 14pt circles, 9pt between edges (23pt pitch), the first
    // left edge 9pt in, and the row vertically centred in the 44pt band.
    assert_eq!(
        layout.buttons,
        vec![
            (StandInControl::Close, Rect::new(109.0, 65.0, 14.0, 14.0)),
            (
                StandInControl::Minimize,
                Rect::new(109.0 + 23.0, 65.0, 14.0, 14.0)
            ),
            (
                StandInControl::Fullscreen,
                Rect::new(109.0 + 46.0, 65.0, 14.0, 14.0)
            ),
        ]
    );
    assert_eq!(
        layout.hit_rect(StandInControl::Close),
        Some(Rect::new(105.0, 61.0, 22.0, 22.0))
    );
    for pair in layout.hit_rects.windows(2) {
        let left = pair[0].1;
        let right = pair[1].1;
        assert!(left.origin.x + left.size.width <= right.origin.x);
    }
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
        Some(Rect::new(9.0 + 23.0, 15.0, 14.0, 14.0))
    );

    let only_close = standin_control_cluster(
        standin(0.0, 0.0, 400.0, 300.0),
        &[StandInControl::Close],
        &spec,
    )
    .expect("close fits");
    assert_eq!(only_close.buttons.len(), 1);
    assert_eq!(
        only_close.button(StandInControl::Close),
        Some(Rect::new(9.0, 15.0, 14.0, 14.0))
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
fn availability_must_be_present_and_enabled_to_be_actionable() {
    assert!(ControlAvailability::available().is_actionable());
    assert!(!ControlAvailability::disabled().is_actionable());
    assert!(!ControlAvailability::missing().is_actionable());
}
