//! The overlay reveal probe memo: skip WindowServer IPC while nothing changed.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

fn reset_reads(world: &Rc<RefCell<TestWorld>>) {
    let world = world.borrow();
    world.displays_reads.set(0);
    world.hit_test_order_reads.set(0);
}

#[test]
fn a_flying_stand_in_skips_overlay_reveal_probes() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    host.presentation = Box::new(slat_platform_api::legacy::NativeAnim::default());
    world.borrow_mut().hit_test_order = vec![];
    let placement = last_slot_handle_placement(&interaction);
    world.borrow_mut().pointer = handle_hit_point(&placement).expect("handle pixel");
    let now = Instant::now();
    host.start_stand_in_frame_animation(
        LogicalWindowId(1),
        Rect::new(100.0, 100.0, 200.0, 100.0),
        Rect::new(400.0, 100.0, 200.0, 100.0),
        now,
    );
    reset_reads(&world);

    host.advance_overlay_reveal(now + Duration::from_millis(16));

    assert_eq!(
        world.borrow().hit_test_order_reads.get(),
        0,
        "flight owns the screen; no hit-test enumeration"
    );
    assert_eq!(
        world.borrow().displays_reads.get(),
        0,
        "flight owns the screen; no display inventory read"
    );
}

#[test]
fn a_stationary_pointer_with_clean_layout_skips_window_server_ipc() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    host.presentation = Box::new(slat_platform_api::legacy::NativeAnim::default());
    world.borrow_mut().hit_test_order = vec![];
    let placement = last_slot_handle_placement(&interaction);
    world.borrow_mut().pointer = handle_hit_point(&placement).expect("handle pixel");
    let now = Instant::now();

    host.advance_overlay_reveal(now);
    assert!(
        world.borrow().hit_test_order_reads.get() >= 1,
        "the first probe still reads the stack"
    );
    assert!(
        world.borrow().displays_reads.get() >= 1,
        "the first probe still reads displays"
    );

    reset_reads(&world);
    host.advance_overlay_reveal(now + Duration::from_millis(16));
    host.advance_overlay_reveal(now + Duration::from_millis(32));

    assert_eq!(
        world.borrow().hit_test_order_reads.get(),
        0,
        "unchanged pointer and layout skip the hit-test enumeration"
    );
    assert_eq!(
        world.borrow().displays_reads.get(),
        0,
        "unchanged pointer and layout skip the display inventory"
    );
}

#[test]
fn one_tick_with_hover_and_dividers_reads_displays_once() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    host.presentation = Box::new(slat_platform_api::legacy::NativeAnim::default());
    world.borrow_mut().hit_test_order = vec![];
    let placement = last_slot_handle_placement(&interaction);
    let point = Point::new(
        placement.slot_rect.origin.x + placement.slot_rect.size.width / 2.0,
        placement.slot_rect.origin.y + placement.slot_rect.size.height / 2.0,
    );
    world.borrow_mut().pointer = point;
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    host.mark_overlay_stack_dirty();
    reset_reads(&world);

    host.advance_overlay_reveal(Instant::now());

    assert!(
        world.borrow().hit_test_order_reads.get() >= 1,
        "the dirty tick re-probes the hit-test order"
    );
    assert_eq!(
        world.borrow().displays_reads.get(),
        1,
        "hover and divider placements share one display inventory read"
    );
}

#[test]
fn a_pointer_outside_geometry_skips_hit_test_until_it_enters_a_handle() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    host.presentation = Box::new(slat_platform_api::legacy::NativeAnim::default());
    world.borrow_mut().hit_test_order = vec![];
    let placement = last_slot_handle_placement(&interaction);
    let handle_point = handle_hit_point(&placement).expect("handle pixel");
    let now = Instant::now();

    // Prime the snapshot at a point far outside every Slot and handle.
    world.borrow_mut().pointer = Point::new(5000.0, 5000.0);
    host.advance_overlay_reveal(now);
    reset_reads(&world);
    world.borrow_mut().pointer = Point::new(5100.0, 5100.0);
    host.advance_overlay_reveal(now + Duration::from_millis(16));
    assert_eq!(
        world.borrow().hit_test_order_reads.get(),
        0,
        "pure geometry rejects a pointer outside every Slot, handle and divider"
    );

    // Moving into the handle must probe and reveal it normally.
    world.borrow_mut().pointer = handle_point;
    host.advance_overlay_reveal(now + Duration::from_millis(32));
    assert!(
        world.borrow().hit_test_order_reads.get() >= 1,
        "the handle region needs the WindowServer stack"
    );
    assert_eq!(
        host.slot_handle_hovered(),
        Some(placement.source_window),
        "the tick resolves the Slot under the newly entered handle"
    );
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point: handle_point,
    });
    assert!(
        last_slot_handle_placement(&interaction).revealed,
        "the overlay reveal triggers once the pointer enters the handle"
    );
}

#[test]
fn marking_the_layout_dirty_reprobes_a_stationary_pointer() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    host.presentation = Box::new(slat_platform_api::legacy::NativeAnim::default());
    world.borrow_mut().hit_test_order = vec![];
    let placement = last_slot_handle_placement(&interaction);
    world.borrow_mut().pointer = handle_hit_point(&placement).expect("handle pixel");
    let now = Instant::now();
    host.advance_overlay_reveal(now);
    reset_reads(&world);

    host.mark_overlay_stack_dirty();
    host.advance_overlay_reveal(now + Duration::from_millis(16));

    assert!(
        world.borrow().hit_test_order_reads.get() >= 1,
        "a dirty layout forces a fresh hit-test probe"
    );
    assert!(
        world.borrow().displays_reads.get() >= 1,
        "a dirty layout forces a fresh display read"
    );
}
