use super::super::{StandInHost, StandInHostPorts};
use super::support::legacy_surface_to_logical;
use super::support::{Presenter, RecordingDiagnostics, RecordingWriter, Runtime, screenshot};
use slat_platform_api::legacy::LogicalWindowId;
use slat_platform_api::legacy::{
    LiveWindow, Point, ProcessId, Rect, SpaceId, StandInContent, StandInLanding, StandInPresenter,
    StandInWrite, Window, WindowId, WindowLayer,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

const COVER: Rect = Rect::new(100.0, 100.0, 400.0, 200.0);

fn live_window(id: WindowId, frame: Rect) -> LiveWindow {
    LiveWindow {
        window: Window {
            id,
            pid: ProcessId(7),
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

fn scripted_state(window: Option<LiveWindow>) -> slat_testkit::ScriptedDesktopState {
    let mut state = slat_testkit::ScriptedDesktopState::default();
    if let Some(window) = window {
        state.windows.push(window);
    }
    state
}

/// `(wrapper, dismissed window ids, presented events)`
type SettleFixture = (
    StandInHost,
    Rc<RefCell<Vec<WindowId>>>,
    Rc<RefCell<Vec<(WindowId, StandInContent)>>>,
);

fn settle_fixture(desktop: &slat_testkit::ScriptedDesktop, presenter: Presenter) -> SettleFixture {
    settle_fixture_with_fade(desktop, presenter, 500)
}

fn settle_fixture_with_fade(
    desktop: &slat_testkit::ScriptedDesktop,
    presenter: Presenter,
    standin_fade_out_duration_ms: u32,
) -> SettleFixture {
    let dismissed = presenter.dismissed.clone();
    let events = presenter.events.clone();
    let managed = StandInHost::new(
        StandInHostPorts {
            presenter: Box::new(presenter),
            snapshots: Box::new(Rc::new(RefCell::new(Runtime::default()))),
            writer: Box::new(RecordingWriter::default()),
            window_reading: Box::new(desktop.clone()),
            display_reading: Box::new(desktop.clone()),
            diagnostics: Box::new(RecordingDiagnostics::default()),
        },
        standin_fade_out_duration_ms,
    );
    (managed, dismissed, events)
}

#[test]
fn settle_hides_the_cover_only_when_every_live_fact_says_the_window_is_there() {
    let window_id = WindowId(80);
    let desktop =
        slat_testkit::ScriptedDesktop::new(scripted_state(Some(live_window(window_id, COVER))));
    let (mut managed, dismissed, events) = settle_fixture(&desktop, Presenter::default());

    managed.present(
        legacy_surface_to_logical(window_id),
        COVER,
        StandInContent::Snapshot(Some(screenshot(5))),
    );
    assert_eq!(
        StandInHost::settle_landing(
            &mut managed,
            legacy_surface_to_logical(window_id),
            StandInWrite::Written,
            None,
        ),
        StandInLanding::Hide,
        "a visible, unminimized, unclipped window at the target lets the cover go"
    );

    assert_eq!(*dismissed.borrow(), vec![window_id]);
    assert_eq!(events.borrow().len(), 1, "settle-hide never re-presents");
    assert_eq!(
        managed.presented_content(legacy_surface_to_logical(window_id)),
        None
    );
    assert!(managed.presented_all().next().is_none());
}

/// One disagreeing fact keeps the cover; the same fixture drains to `Hide`
/// once the fact is fixed, so the test pins the fact and not the plumbing.
#[test]
fn settle_keeps_the_cover_when_any_live_fact_says_the_window_cannot_be_shown() {
    let window_id = WindowId(81);
    type Mutation = Box<dyn Fn(&mut slat_testkit::ScriptedDesktopState)>;
    let cases: Vec<(&str, StandInWrite, Mutation)> = vec![
        (
            "window minimized",
            StandInWrite::Written,
            Box::new(|state| {
                state.windows[0].is_minimized = true;
            }),
        ),
        (
            "window hidden",
            StandInWrite::Written,
            Box::new(|state| {
                state.windows[0].is_hidden = true;
            }),
        ),
        (
            "live frame disagrees with the target",
            StandInWrite::Written,
            Box::new(|state| state.windows[0].frame = Some(Rect::new(0.0, 0.0, 10.0, 10.0))),
        ),
        (
            "live frame unreadable",
            StandInWrite::Written,
            Box::new(|state| state.windows[0].frame = None),
        ),
        (
            "live window absent",
            StandInWrite::Written,
            Box::new(|state| state.windows.clear()),
        ),
        (
            "live window read fails",
            StandInWrite::Written,
            Box::new(move |state| {
                state.unreadable_live_windows.insert(window_id);
            }),
        ),
        (
            "Space membership read fails",
            StandInWrite::Written,
            Box::new(move |state| {
                state.unreadable_window_spaces.insert(window_id);
            }),
        ),
        (
            "target Space is not visible",
            StandInWrite::Written,
            Box::new(|state| {
                state.window_spaces.insert(WindowId(81), vec![SpaceId(2)]);
            }),
        ),
        (
            "live frame moved off the target",
            StandInWrite::Written,
            Box::new(|state| {
                let far = Rect::new(5000.0, 5000.0, 400.0, 200.0);
                state.windows[0].frame = Some(far);
            }),
        ),
        (
            "write rejected",
            StandInWrite::Rejected,
            Box::new(|_state| {}),
        ),
        (
            "write clamped",
            StandInWrite::ApplicationClamped,
            Box::new(|_state| {}),
        ),
    ];

    for (name, write, mutate) in cases {
        let mut state = scripted_state(Some(live_window(window_id, COVER)));
        state.window_spaces.insert(window_id, vec![SpaceId(1)]);
        mutate(&mut state);
        let desktop = slat_testkit::ScriptedDesktop::new(state);
        let (mut managed, dismissed, events) = settle_fixture(&desktop, Presenter::default());
        managed.present(
            legacy_surface_to_logical(window_id),
            COVER,
            StandInContent::Snapshot(Some(screenshot(6))),
        );

        assert_eq!(
            StandInHost::settle_landing(
                &mut managed,
                legacy_surface_to_logical(window_id),
                write,
                None,
            ),
            StandInLanding::KeepShown,
            "`{name}` must keep the cover up"
        );
        assert!(
            dismissed.borrow().is_empty(),
            "`{name}`: presenter.dismiss must not run"
        );
        assert_eq!(
            events.borrow().len(),
            1,
            "`{name}`: keeping the cover must not re-present (rebuild) it"
        );
        assert_eq!(
            managed.presented_content(legacy_surface_to_logical(window_id)),
            Some(StandInContent::Snapshot(Some(screenshot(6)))),
            "`{name}`: the cached cover content stays available"
        );
        assert_eq!(
            managed
                .presented_all()
                .map(|s| s.logical)
                .collect::<Vec<_>>(),
            vec![legacy_surface_to_logical(window_id)]
        );
    }
}

/// The off-screen case needs the target itself to move, not just the live
/// frame: the frame visibility test uses the presentation target.
#[test]
fn a_target_the_live_window_does_not_occupy_keeps_the_cover() {
    let window_id = WindowId(82);
    let far = Rect::new(5000.0, 5000.0, 400.0, 200.0);
    let state = scripted_state(Some(live_window(window_id, far)));
    let desktop = slat_testkit::ScriptedDesktop::new(state);
    let (mut managed, dismissed, _events) = settle_fixture(&desktop, Presenter::default());
    managed.present(
        legacy_surface_to_logical(window_id),
        far,
        StandInContent::Snapshot(None),
    );

    assert_eq!(
        StandInHost::settle_landing(
            &mut managed,
            legacy_surface_to_logical(window_id),
            StandInWrite::Written,
            None,
        ),
        StandInLanding::KeepShown
    );
    assert!(dismissed.borrow().is_empty());
}

#[test]
fn settling_a_window_that_is_not_presented_is_a_no_op() {
    let desktop = slat_testkit::ScriptedDesktop::default();
    let (mut managed, dismissed, events) = settle_fixture(&desktop, Presenter::default());

    assert_eq!(
        StandInHost::settle_landing(
            &mut managed,
            legacy_surface_to_logical(WindowId(83)),
            StandInWrite::Written,
            None,
        ),
        StandInLanding::Hide,
        "nothing is on screen, so there is nothing left to keep"
    );
    assert!(dismissed.borrow().is_empty());
    assert!(events.borrow().is_empty());
}

/// A `Hidden` proxy is resident but absent from every fact that decides
/// visibility or clicks (ADR-0038 §5): `presented_windows`,
/// `presented_standins`, `stand_in_at` and the Space reconciliation set all
/// read the presentation set, and the inventory is the only place the
/// resident proxy still appears.
#[test]
fn a_hidden_proxy_is_resident_but_present_nowhere_else() {
    let window_id = WindowId(84);
    let desktop =
        slat_testkit::ScriptedDesktop::new(scripted_state(Some(live_window(window_id, COVER))));
    let presenter = Presenter::default();
    let proxies = presenter.proxies.clone();
    let (mut managed, _dismissed, _events) = settle_fixture(&desktop, presenter);

    managed.present(
        legacy_surface_to_logical(window_id),
        COVER,
        StandInContent::Snapshot(Some(screenshot(7))),
    );
    let rect = managed
        .presented(legacy_surface_to_logical(window_id))
        .map(|s| s.rect)
        .expect("presented rect");
    assert_eq!(
        managed
            .presented_all()
            .map(|s| s.logical)
            .collect::<Vec<_>>(),
        vec![legacy_surface_to_logical(window_id)]
    );
    assert_eq!(
        managed.hit_test(Point::new(rect.origin.x + 1.0, rect.origin.y + 1.0)),
        Some(legacy_surface_to_logical(window_id))
    );
    assert_eq!(managed.proxy_inventory().shown, 1);

    // Settling by live facts hides the proxy but keeps it resident; the
    // fake presenter models that by clearing presence, not existence.
    assert_eq!(
        StandInHost::settle_landing(
            &mut managed,
            legacy_surface_to_logical(window_id),
            StandInWrite::Written,
            None,
        ),
        StandInLanding::Hide
    );
    assert!(proxies.borrow().contains_key(&window_id));

    assert!(managed.presented_all().next().is_none());
    assert!(managed.presented_all().next().is_none());
    assert!(
        managed
            .presented(legacy_surface_to_logical(window_id))
            .map(|s| s.rect)
            .is_none()
    );
    assert_eq!(
        managed.hit_test(Point::new(rect.origin.x + 1.0, rect.origin.y + 1.0)),
        None,
        "a hidden proxy must not win the stand-in hit test"
    );
    let inventory = managed.proxy_inventory();
    assert_eq!(
        inventory.resident, 1,
        "the proxy is still resident; only its presentation is gone"
    );
    assert_eq!(inventory.shown, 0);
    assert!(
        inventory.proxies.iter().all(|proxy| !proxy.shown),
        "per-proxy state must agree with the count"
    );

    // The Space reconciliation set is `presented_standins`, which is empty:
    // a hidden proxy is never rebuilt or re-bound from here.
    let reconciliation: BTreeSet<LogicalWindowId> = managed
        .presented_all()
        .filter_map(|s| s.platform_window.map(|w| (s.logical, w)))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|(window_id, _)| window_id)
        .collect();
    assert!(reconciliation.is_empty());
}

#[test]
fn settle_hide_uses_the_configured_fade_duration() {
    let window_id = WindowId(82);
    let desktop =
        slat_testkit::ScriptedDesktop::new(scripted_state(Some(live_window(window_id, COVER))));
    let presenter = Presenter::default();
    let faded = presenter.faded.clone();
    let (mut managed, dismissed, _) = settle_fixture_with_fade(&desktop, presenter, 500);
    managed.present(
        legacy_surface_to_logical(window_id),
        COVER,
        StandInContent::Snapshot(None),
    );
    assert_eq!(
        StandInHost::settle_landing(
            &mut managed,
            legacy_surface_to_logical(window_id),
            StandInWrite::Written,
            None,
        ),
        StandInLanding::Hide
    );
    assert_eq!(*faded.borrow(), vec![(window_id, 500)]);
    assert_eq!(*dismissed.borrow(), vec![window_id]);
}

#[test]
fn settle_hide_with_zero_fade_dismisses_immediately() {
    let window_id = WindowId(83);
    let desktop =
        slat_testkit::ScriptedDesktop::new(scripted_state(Some(live_window(window_id, COVER))));
    let presenter = Presenter::default();
    let faded = presenter.faded.clone();
    let (mut managed, dismissed, _) = settle_fixture_with_fade(&desktop, presenter, 0);
    managed.present(
        legacy_surface_to_logical(window_id),
        COVER,
        StandInContent::Snapshot(None),
    );
    assert_eq!(
        StandInHost::settle_landing(
            &mut managed,
            legacy_surface_to_logical(window_id),
            StandInWrite::Written,
            None,
        ),
        StandInLanding::Hide
    );
    assert!(faded.borrow().is_empty());
    assert_eq!(*dismissed.borrow(), vec![window_id]);
}
