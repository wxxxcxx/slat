//! Native tab handover: a surface switch carrying the same transient
//! `(pid, AXTabGroup hash)` keeps one logical window, one slot and one
//! stand-in, while an unrelated window (even with an identical frame) never
//! merges into it.

use super::*;
use crate::engine_host::EngineDesktop;
use spool_domain::{DirtyReason, LogicalWindowId};
use std::collections::BTreeSet;

const TAB_HASH: u64 = 0xAA11;

fn tab_live(id: u32, tab_group_hash: Option<u64>, on_screen: bool) -> LiveWindow {
    let mut live = live_window(WindowId(id));
    live.window.is_on_screen = on_screen;
    live.tab_group_hash = tab_group_hash;
    live
}

fn push_window(world: &Rc<RefCell<TestWorld>>, live: LiveWindow) {
    let id = live.id();
    let mut world = world.borrow_mut();
    world.windows.push(live);
    world.spaces.insert(id, vec![SpaceId(7)]);
    world
        .frames
        .entry(id)
        .or_insert(Rect::new(0.0, 0.0, 100.0, 100.0));
}

fn chain_ids<D, W, G>(host: &EngineHost<D, W, G>) -> Vec<LogicalWindowId>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    current_view(&host.spaces).window_chain().window_ids()
}

fn ratios<D, W, G>(host: &EngineHost<D, W, G>) -> Vec<f64>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    current_view(&host.spaces).slot_profile().ratios().to_vec()
}

fn set_old_offscreen_and_add(
    world: &Rc<RefCell<TestWorld>>,
    old_surface: WindowId,
    new_id: u32,
    tab_group_hash: Option<u64>,
) {
    {
        let mut state = world.borrow_mut();
        if let Some(old) = state
            .windows
            .iter_mut()
            .find(|live| live.id() == old_surface)
        {
            old.window.is_on_screen = false;
        }
    }
    push_window(world, tab_live(new_id, tab_group_hash, true));
}

#[test]
fn switching_existing_tab_rebinds_without_reflow() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows[0].tab_group_hash = Some(TAB_HASH);
    host.start();
    let logical = host
        .identity
        .logical_id_for_surface(WindowId(1))
        .expect("the tab surface is bound");
    assert_eq!(logical, LogicalWindowId(1));
    let chain_before = chain_ids(&host);
    let ratios_before = ratios(&host);
    let slot_frame = world.borrow().frames[&WindowId(1)];
    let _ = host.scheduler.take_for_tick();

    set_old_offscreen_and_add(&world, WindowId(1), 3, Some(TAB_HASH));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));

    assert_eq!(host.identity.active_surface(logical), Some(WindowId(3)));
    assert!(host.identity.is_retired_surface(WindowId(1)));
    assert_eq!(
        chain_ids(&host),
        chain_before,
        "no slot is added or reordered"
    );
    assert_eq!(
        ratios(&host),
        ratios_before,
        "slot width ratios are unchanged"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(3)),
        Some(&slot_frame),
        "the new surface is aligned to the existing slot geometry"
    );
    let mark = host.scheduler.take_for_tick();
    assert!(
        mark.is_none_or(|mark| !mark.contains(DirtyReason::WindowVanished)),
        "the handover must not schedule a WindowGone reflow"
    );

    host.request_reconcile();
    assert_eq!(chain_ids(&host), chain_before);
    assert_eq!(host.identity.active_surface(logical), Some(WindowId(3)));
}

#[test]
fn adding_and_closing_non_last_tabs_never_adds_extra_slots() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows[0].tab_group_hash = Some(TAB_HASH);
    host.start();
    let logical = LogicalWindowId(1);
    let chain_before = chain_ids(&host);

    // A new tab surface joins the same window; the previous surface leaves.
    set_old_offscreen_and_add(&world, WindowId(1), 3, Some(TAB_HASH));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.identity.active_surface(logical), Some(WindowId(3)));
    assert_eq!(chain_ids(&host), chain_before);

    // Closing that non-last tab switches back to the first tab's surface.
    set_old_offscreen_and_add(&world, WindowId(3), 4, Some(TAB_HASH));
    {
        let mut state = world.borrow_mut();
        if let Some(first) = state
            .windows
            .iter_mut()
            .find(|live| live.id() == WindowId(1))
        {
            first.window.is_on_screen = true;
        }
        if let Some(current) = state
            .windows
            .iter_mut()
            .find(|live| live.id() == WindowId(4))
        {
            current.window.is_on_screen = false;
        }
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.identity.active_surface(logical), Some(WindowId(1)));
    assert_eq!(chain_ids(&host), chain_before);
}

#[test]
fn closing_down_to_one_tab_keeps_the_logical_window_and_slot() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows[0].tab_group_hash = Some(TAB_HASH);
    host.start();
    let logical = LogicalWindowId(1);
    let chain_before = chain_ids(&host);

    world.borrow_mut().windows[0].tab_group_hash = None;
    host.request_reconcile();

    assert_eq!(
        host.identity
            .binding(logical)
            .and_then(|binding| binding.tab_group_hash),
        None,
        "the collapsed tab bar only clears the transient token"
    );
    assert_eq!(host.identity.active_surface(logical), Some(WindowId(1)));
    assert_eq!(chain_ids(&host), chain_before);
}

#[test]
fn dragging_a_tab_out_allocates_an_independent_logical_window_and_slot() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows[0].tab_group_hash = Some(TAB_HASH);
    host.start();
    let tab_logical = LogicalWindowId(1);
    let chain_before = chain_ids(&host);

    push_window(&world, tab_live(4, None, true));
    host.request_reconcile();
    let detached_none = host
        .identity
        .logical_id_for_surface(WindowId(4))
        .expect("the detached window is bound");
    assert_ne!(detached_none, tab_logical);
    assert_eq!(chain_ids(&host).len(), chain_before.len() + 1);

    push_window(&world, tab_live(5, Some(TAB_HASH ^ 1), true));
    host.request_reconcile();
    let detached_other = host
        .identity
        .logical_id_for_surface(WindowId(5))
        .expect("the other-hash window is bound");
    assert_ne!(detached_other, tab_logical);
    assert_ne!(detached_other, detached_none);
    let chain = chain_ids(&host);
    assert_eq!(chain.len(), chain_before.len() + 2);
    assert!(chain.contains(&tab_logical));
    assert!(chain.contains(&detached_none));
    assert!(chain.contains(&detached_other));
}

#[test]
fn identical_frame_windows_of_the_same_app_never_merge() {
    let (mut host, world, _) = host_with_state();
    {
        let mut state = world.borrow_mut();
        state.windows[0].tab_group_hash = None;
        state.windows[1].tab_group_hash = None;
        for live in &mut state.windows {
            live.window.pid = ProcessId(9);
            live.frame = Some(Rect::new(0.0, 0.0, 100.0, 100.0));
            live.window.cg_bounds = Some(Rect::new(0.0, 0.0, 100.0, 100.0));
        }
    }
    host.start();
    let chain = chain_ids(&host);
    assert_eq!(chain.len(), 2);
    assert_eq!(chain.iter().copied().collect::<BTreeSet<_>>().len(), 2);
    assert_ne!(
        host.identity.logical_id_for_surface(WindowId(1)),
        host.identity.logical_id_for_surface(WindowId(2))
    );

    // Different tab-group hashes are equally insufficient to merge.
    let (mut host, world, _) = host_with_state();
    {
        let mut state = world.borrow_mut();
        state.windows[0].tab_group_hash = Some(1);
        state.windows[1].tab_group_hash = Some(2);
    }
    host.start();
    assert_ne!(
        host.identity.logical_id_for_surface(WindowId(1)),
        host.identity.logical_id_for_surface(WindowId(2))
    );
    assert_eq!(chain_ids(&host).len(), 2);
}

#[test]
fn monocle_survives_a_tab_switch_even_when_focus_arrives_first() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows[0].tab_group_hash = Some(TAB_HASH);
    host.start();
    let logical = LogicalWindowId(1);
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(host.spaces.maximize_target(), Some(logical));

    set_old_offscreen_and_add(&world, WindowId(1), 3, Some(TAB_HASH));
    // The click's focus event can beat the appeared fact: focus registers the
    // new surface before the handover has seen its tab-group token.
    world.borrow_mut().focused_window = Some(WindowId(3));
    world.borrow_mut().focused_now = Some(WindowId(3));
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(3))));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.request_reconcile();

    assert!(
        host.spaces.is_monocle_in_space(SpaceId(7)),
        "the tab switch must not leave Monocle"
    );
    assert_eq!(
        host.spaces.maximize_target(),
        Some(logical),
        "the target stays the same logical window"
    );
    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(3)),
        "the focus ring follows the new surface"
    );
    assert_eq!(host.focus_event(), Some(logical));
}

#[test]
fn standin_survives_a_tab_switch_and_rebinds_to_the_new_surface() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(standins.clone()), Box::new(TestInteraction));
    world.borrow_mut().windows[0].tab_group_hash = Some(TAB_HASH);
    host.start();
    let logical = LogicalWindowId(1);
    host.standins.present(
        logical,
        Rect::new(0.0, 0.0, 100.0, 100.0),
        StandInContent::Snapshot(None),
    );
    standins.events.borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    set_old_offscreen_and_add(&world, WindowId(1), 3, Some(TAB_HASH));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.request_reconcile();

    assert_eq!(
        standins.surface_bindings.borrow().get(&logical),
        Some(&WindowId(3)),
        "the stand-in host maps the logical window to its new surface"
    );
    assert!(
        standins.rebinds.borrow().contains(&(logical, WindowId(3))),
        "the handover goes through the explicit rebind entry"
    );
    assert!(
        standins.events.borrow().is_empty(),
        "the presented stand-in is neither dismissed nor retired: {:?}",
        standins.events.borrow()
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no stand-in is rebuilt"
    );
}
