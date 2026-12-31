use super::{StandInLanding, StandInLandingFacts, StandInWrite, stand_in_landing};
use crate::legacy::{
    DisplayId, DisplayInfo, LiveWindow, ProcessId, Rect, SpaceId, SpaceInfo, SpaceType, Window,
    WindowLayer,
};

const TARGET: Rect = Rect::new(100.0, 100.0, 800.0, 600.0);

fn display(current: Option<u64>, listed: &[u64]) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
        visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
        menu_bar_height: 25.0,
        spaces: Some(
            listed
                .iter()
                .map(|id| SpaceInfo {
                    id: SpaceId(*id),
                    kind: SpaceType::UserDesktop,
                })
                .collect(),
        ),
        current_space: current.map(SpaceId),
        name: "main".into(),
        is_active: true,
    }
}

fn live(frame: Rect) -> LiveWindow {
    LiveWindow {
        window: Window {
            id: crate::legacy::WindowId(9),
            pid: ProcessId(9),
            app_name: Some("app".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        },
        frame: Some(frame),
        title: None,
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

/// Every fact says the real window is what the user now sees.
fn showable() -> (LiveWindow, DisplayInfo) {
    (live(TARGET), display(Some(1), &[1]))
}

fn landing(facts: &StandInLandingFacts<'_>) -> StandInLanding {
    stand_in_landing(facts)
}

#[test]
fn every_fact_agreeing_hides_the_proxy() {
    let (window, screen) = showable();
    let displays = [screen];
    assert_eq!(
        landing(&StandInLandingFacts {
            live: Some(&window),
            target: TARGET,
            window_spaces: Some(&[SpaceId(1)]),
            displays: Some(&displays),
            write: StandInWrite::Written,
        }),
        StandInLanding::Hide
    );
}

/// The table the ticket asks for: exactly one fact says "cannot", every
/// other fact is the fully showable baseline.
#[test]
fn any_single_disagreeing_fact_keeps_the_proxy_shown() {
    type Mutation = Box<dyn Fn(&mut LiveWindow, &mut DisplayInfo)>;
    let cases: Vec<(&str, Mutation)> = vec![
        (
            "target Space is not visible",
            Box::new(|_window, screen| {
                *screen = display(Some(2), &[1, 2]);
            }),
        ),
        (
            "target frame is off screen",
            Box::new(|_window, _screen| {}),
        ),
        (
            "window is minimized",
            Box::new(|window, _screen| window.is_minimized = true),
        ),
        (
            "window is hidden",
            Box::new(|window, _screen| window.is_hidden = true),
        ),
        (
            "live frame does not agree with the target",
            Box::new(|window, _screen| window.frame = Some(Rect::new(0.0, 0.0, 10.0, 10.0))),
        ),
        (
            "live frame is unreadable",
            Box::new(|window, _screen| window.frame = None),
        ),
    ];

    for (name, mutate) in cases {
        let (mut window, mut screen) = showable();
        mutate(&mut window, &mut screen);
        // The off-screen case needs the target itself out of the display.
        let target = if name == "target frame is off screen" {
            Rect::new(5000.0, 5000.0, 800.0, 600.0)
        } else {
            TARGET
        };
        if name == "target frame is off screen" {
            window.frame = Some(target);
        }
        let displays = [screen];
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target,
                window_spaces: Some(&[SpaceId(1)]),
                displays: Some(&displays),
                write: StandInWrite::Written,
            }),
            StandInLanding::KeepShown,
            "the `{name}` fact alone must keep the cover up"
        );
    }
}

#[test]
fn a_write_that_did_not_land_keeps_the_proxy_shown() {
    let (window, screen) = showable();
    let displays = [screen];
    for write in [StandInWrite::Rejected, StandInWrite::ApplicationClamped] {
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target: TARGET,
                window_spaces: Some(&[SpaceId(1)]),
                displays: Some(&displays),
                write,
            }),
            StandInLanding::KeepShown,
            "{write:?} is not evidence the real window is there"
        );
    }
}

/// A read that fails or answers nothing is "cannot show", never "shows".
#[test]
fn unreadable_facts_are_never_read_as_success() {
    let (window, screen) = showable();
    let displays = [screen];

    assert_eq!(
        landing(&StandInLandingFacts {
            live: None,
            target: TARGET,
            window_spaces: Some(&[SpaceId(1)]),
            displays: Some(&displays),
            write: StandInWrite::Written,
        }),
        StandInLanding::KeepShown,
        "an unreadable live window keeps the cover"
    );
    assert_eq!(
        landing(&StandInLandingFacts {
            live: Some(&window),
            target: TARGET,
            window_spaces: None,
            displays: Some(&displays),
            write: StandInWrite::Written,
        }),
        StandInLanding::KeepShown,
        "an unreadable/absent Space membership keeps the cover"
    );
    assert_eq!(
        landing(&StandInLandingFacts {
            live: Some(&window),
            target: TARGET,
            window_spaces: Some(&[SpaceId(1)]),
            displays: None,
            write: StandInWrite::Written,
        }),
        StandInLanding::KeepShown,
        "an unreadable display inventory keeps the cover"
    );
}

#[test]
fn a_space_no_display_lists_keeps_the_proxy_shown() {
    let (window, screen) = showable();
    let displays = [screen];
    assert_eq!(
        landing(&StandInLandingFacts {
            live: Some(&window),
            target: TARGET,
            window_spaces: Some(&[SpaceId(7)]),
            displays: Some(&displays),
            write: StandInWrite::Written,
        }),
        StandInLanding::KeepShown,
        "no owner display means no visible_frame to prove the target fits"
    );
    assert_eq!(
        landing(&StandInLandingFacts {
            live: Some(&window),
            target: TARGET,
            window_spaces: Some(&[]),
            displays: Some(&displays),
            write: StandInWrite::Written,
        }),
        StandInLanding::KeepShown,
        "an empty membership is not a visible Space"
    );
}

#[test]
fn the_frame_visibility_rule_is_the_restore_one() {
    // Touching the visible frame's edge is visible; one point past is not.
    let (mut window, screen) = showable();
    let displays = [screen];
    let at_edge = Rect::new(0.0, 25.0, 1920.0, 1030.0);
    window.frame = Some(at_edge);
    assert_eq!(
        landing(&StandInLandingFacts {
            live: Some(&window),
            target: at_edge,
            window_spaces: Some(&[SpaceId(1)]),
            displays: Some(&displays),
            write: StandInWrite::Written,
        }),
        StandInLanding::Hide
    );
    let past_edge = Rect::new(0.0, 25.0, 1920.5, 1030.0);
    window.frame = Some(past_edge);
    assert_eq!(
        landing(&StandInLandingFacts {
            live: Some(&window),
            target: past_edge,
            window_spaces: Some(&[SpaceId(1)]),
            displays: Some(&displays),
            write: StandInWrite::Written,
        }),
        StandInLanding::KeepShown
    );
}
