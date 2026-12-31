//! The resident Underlay focus border is driven only by the live focus trace
//! on a managed tiling window of the current Space.

use super::super::*;
use slat_platform_api::legacy::{BackdropState, BackdropSurfaceKey};

fn focused_border_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
    RecordingInteraction,
) {
    let interaction = RecordingInteraction::default();
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_state_components(standins.clone().into(), Box::new(interaction.clone()));
    host.start();
    install_drag_tree(&mut host);
    (host, world, standins, interaction)
}

fn focused_last(
    world: &Rc<RefCell<TestWorld>>,
) -> Option<slat_platform_api::legacy::BackdropSurface> {
    world
        .borrow()
        .backdrop
        .last()
        .and_then(|entry| entry.as_ref())
        .and_then(|surfaces| {
            surfaces
                .iter()
                .find(|surface| surface.state == BackdropState::Focused)
                .copied()
        })
}

#[test]
fn a_live_focused_tiled_window_paints_the_singleton_focused_border() {
    let (mut host, world, _standins, _interaction) = focused_border_host();
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(2), Rect::new(120.0, 80.0, 400.0, 300.0));
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));

    let border = focused_last(&world).expect("the focused border is presented");
    assert_eq!(border.key, BackdropSurfaceKey::Focused);
    assert_eq!(border.state, BackdropState::Focused);
}

#[test]
fn focus_on_an_unmanaged_window_hides_the_focused_border() {
    let (mut host, world, _standins, _interaction) = focused_border_host();
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(99))));
    assert!(
        focused_last(&world).is_none(),
        "an unmanaged focused surface paints no border"
    );
}

#[test]
fn no_focus_hides_the_focused_border() {
    let (mut host, world, _standins, _interaction) = focused_border_host();
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));
    assert!(focused_last(&world).is_some());
    host.on_system_event(SystemEvent::FocusChanged(None));
    assert!(
        focused_last(&world).is_none(),
        "losing focus hides the border"
    );
}

#[test]
fn switching_focus_reuses_the_same_singleton_key_with_a_new_container_rect() {
    let (mut host, world, _standins, _interaction) = focused_border_host();
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));
    let first = focused_last(&world).expect("first window border");
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(2))));
    let second = focused_last(&world).expect("second window border");
    assert_eq!(first.key, second.key);
    assert_eq!(first.key, BackdropSurfaceKey::Focused);
    assert_ne!(
        first.rect, second.rect,
        "the rect moves to the new container"
    );
}
