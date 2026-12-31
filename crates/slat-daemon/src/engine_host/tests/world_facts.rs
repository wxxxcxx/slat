//! Live `engine_host` path consumes `WorldFacts` binding `SizeConstraints`
//! (including snapshot gate measurement) through `CoreMachine::apply_facts`.

use super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn live_reconcile_consumes_world_facts_binding_constraints_through_apply_facts() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let logical = LogicalWindowId(1);
    assert!(
        host.core.window_facts(logical).is_some(),
        "the live reconcile pass feeds WorldFacts into the core"
    );

    let mut constrained = WindowLimits::unconstrained();
    constrained.max_width = Some(300.0);
    constrained.max_width_known = true;
    world.borrow_mut().limits.insert(WindowId(1), constrained);
    host.scheduler
        .mark_dirty(slat_engine::DirtyReason::WindowResized);
    host.on_tick();

    let facts = host
        .core
        .window_facts(logical)
        .expect("core stores the applied window facts");
    assert_eq!(
        facts.constraints.max.map(|size| size.width),
        Some(300.0),
        "the snapshot gate measured the binding max into WorldFacts"
    );
    let frame = world.borrow().frames[&WindowId(1)];
    assert!(
        (frame.size.width - 300.0).abs() <= 2.0,
        "the layout pass consumes the constraint core accepted: {frame:?}"
    );
    assert!(
        frame.origin.x > 0.0,
        "a max-constrained slot centres the attained frame: {frame:?}"
    );

    constrained.max_width = Some(260.0);
    world.borrow_mut().limits.insert(WindowId(1), constrained);
    host.scheduler
        .mark_dirty(slat_engine::DirtyReason::WindowResized);
    host.on_tick();
    let facts = host.core.window_facts(logical).expect("updated facts");
    assert_eq!(
        facts.constraints.max.map(|size| size.width),
        Some(260.0),
        "a constraint change takes effect through apply_facts"
    );
    let frame = world.borrow().frames[&WindowId(1)];
    assert!(
        (frame.size.width - 260.0).abs() <= 2.0,
        "the reflow uses the newly applied constraint: {frame:?}"
    );
}
