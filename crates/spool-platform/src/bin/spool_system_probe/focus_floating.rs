use super::*;

pub(super) fn container_geometry_for(window_id: WindowId, screen_bounds: Rect) -> Rect {
    let config = LayoutConfig {
        padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        gap: 0.0,
        ..LayoutConfig::default()
    };
    let mut tree = ContainerTree::new(config);
    tree.insert_dwindle(&[window_id], screen_bounds);
    tree.compute_layout(screen_bounds)
        .into_values()
        .next()
        .unwrap_or_default()
}

pub(super) fn assert_readback(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let actual = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} readback frame was unreadable")))?;
    if (actual.origin.x - expected.origin.x).abs() > spool_domain::ORIGIN_TOLERANCE
        || (actual.origin.y - expected.origin.y).abs() > spool_domain::ORIGIN_TOLERANCE
        || (actual.size.width - expected.size.width).abs() > spool_domain::SIZE_TOLERANCE
        || (actual.size.height - expected.size.height).abs() > spool_domain::SIZE_TOLERANCE
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} AX readback mismatch: expected {expected:?}, got {actual:?}"
        )));
    }
    println!(
        "write_readback={label} frame:{:.0}x{:.0} at {:.0},{:.0}",
        actual.size.width, actual.size.height, actual.origin.x, actual.origin.y
    );
    Ok(())
}

pub(super) fn assert_eq_rect(
    actual: Rect,
    expected: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    if actual != expected {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed: expected {expected:?}, got {actual:?}"
        )));
    }
    Ok(())
}

pub(super) fn probe_focus(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    screen: Rect,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "focus probe needs three helper windows, got {window_ids:?}"
        )));
    }
    let (window_a, window_b, window_c) = (window_ids[0], window_ids[1], window_ids[2]);
    let leaf_a = ContainerNode::leaf(NodeId(101), window_a);
    let leaf_b = ContainerNode::leaf(NodeId(102), window_b);
    let leaf_c = ContainerNode::leaf(NodeId(103), window_c);
    let vertical = ContainerNode::split(
        NodeId(104),
        SplitOrientation::Vertical,
        vec![leaf_b.clone(), leaf_c.clone()],
        None,
    );
    let root = ContainerNode::split(
        NodeId(105),
        SplitOrientation::Horizontal,
        vec![leaf_a.clone(), vertical.clone()],
        None,
    );
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root.clone()));
    tree.set_focused_node(Some(leaf_a.id()));
    let writer = SystemWindowWriter::new();
    let mut backdrop =
        SystemFocusBackdrop::new(spool_domain::FocusBackdropPresentationSpec::default())
            .map_err(|error| ProbeFailure::Failed(format!("create focus backdrop: {error}")))?;

    assert_eq!(
        tree.focus_direction(FocusDirection::Right),
        Some(leaf_b.id())
    );
    verify_focus_target(desktop, &writer, window_b, window_ids, "right")?;
    present_and_verify_bubble(&mut backdrop, &tree, leaf_b.id(), screen, "right leaf")?;

    assert_eq!(
        tree.focus_direction(FocusDirection::Down),
        Some(leaf_c.id())
    );
    verify_focus_target(desktop, &writer, window_c, window_ids, "down")?;
    assert_eq!(tree.focus_direction(FocusDirection::Up), Some(leaf_b.id()));
    verify_focus_target(desktop, &writer, window_b, window_ids, "up")?;
    assert_eq!(
        tree.focus_direction(FocusDirection::Left),
        Some(leaf_a.id())
    );
    verify_focus_target(desktop, &writer, window_a, window_ids, "left")?;

    assert_eq!(tree.focus_parent(), Some(root.id()));
    present_and_verify_bubble(&mut backdrop, &tree, root.id(), screen, "parent split")?;
    assert_eq!(tree.focus_child(), Some(leaf_a.id()));
    assert_eq!(tree.focus_next(), Some(leaf_b.id()));
    tree.focus_parent();
    assert_eq!(tree.focus_prev(), Some(leaf_a.id()));
    verify_focus_target(desktop, &writer, window_a, window_ids, "next-prev")?;

    backdrop.present(None, None);
    if backdrop.is_visible() {
        return Err(ProbeFailure::Failed(
            "focus backdrop stayed visible after present(None)".into(),
        ));
    }
    println!("focus_bubble=hidden");

    let floating =
        FocusBackdropPlacement::for_tree(&tree, FocusOwner::Floating(window_b), true, screen);
    if floating.is_some() {
        return Err(ProbeFailure::Failed(
            "floating focus owner produced a tiling bubble placement".into(),
        ));
    }
    backdrop.present(Some(spool_domain::SpaceId(1)), floating);
    if backdrop.is_visible() {
        return Err(ProbeFailure::Failed(
            "ownership switch to floating left the tiling bubble visible".into(),
        ));
    }
    println!("focus_owner=floating bubble:hidden");
    Ok(())
}

pub(super) fn probe_floating(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    screen: Rect,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 4 {
        return Err(ProbeFailure::Failed(format!(
            "floating probe needs four helper windows, got {window_ids:?}"
        )));
    }
    let window_a = window_ids[0];
    let window_b = window_ids[1];
    let window_c = window_ids[2];
    let fixed_window = window_ids[3];
    let writer = SystemWindowWriter::new();

    // Each AXRaise moves its target below the frontmost app window. Raising
    // bottom-to-top therefore leaves the final layer entry on top.
    writer.activate(window_c).map_err(|error| {
        ProbeFailure::Failed(format!("bring floating helper app forward: {error}"))
    })?;
    thread::sleep(Duration::from_millis(120));
    for window_id in [window_a, window_b, window_c] {
        writer.raise(window_id).map_err(|error| {
            ProbeFailure::Failed(format!("floating raise {window_id:?}: {error}"))
        })?;
        thread::sleep(Duration::from_millis(80));
    }
    thread::sleep(Duration::from_millis(120));
    let center = desktop
        .live_window(window_c)
        .map_err(|error| ProbeFailure::Failed(format!("floating layer center read: {error}")))?
        .and_then(|window| window.frame)
        .map(|frame| {
            Point::new(
                frame.origin.x + frame.size.width / 2.0,
                frame.origin.y + frame.size.height / 2.0,
            )
        })
        .ok_or_else(|| ProbeFailure::Failed("floating helper frame was unreadable".into()))?;
    let order = desktop
        .window_ids_at(center)
        .map_err(|error| ProbeFailure::Failed(format!("floating layer order: {error}")))?;
    let helper_order: Vec<_> = order
        .iter()
        .copied()
        .filter(|window_id| [window_a, window_b, window_c].contains(window_id))
        .collect();
    if helper_order.first() != Some(&window_c) {
        return Err(ProbeFailure::Failed(format!(
            "floating raise order did not leave the last entry on top: {helper_order:?}"
        )));
    }
    println!(
        "floating_raise_order=bottom_to_top:{:?} front_to_back:{helper_order:?}",
        [window_a, window_b, window_c]
    );

    let mut engine = EngineState::new(LayoutConfig::default());
    engine.retile(&[window_a, window_b], screen);
    engine.add_floating_window(window_c);
    engine.add_floating_window(fixed_window);
    if !engine.focus_floating_window(fixed_window) {
        return Err(ProbeFailure::Failed(
            "floating engine did not accept a real helper window".into(),
        ));
    }
    engine.remove_window(fixed_window);
    if engine.model().focus_owner() != FocusOwner::Floating(window_c) {
        return Err(ProbeFailure::Failed(format!(
            "focus fallback after losing the top float was {:?}",
            engine.model().focus_owner()
        )));
    }
    writer
        .activate(window_c)
        .map_err(|error| ProbeFailure::Failed(format!("fallback float activate: {error}")))?;
    thread::sleep(Duration::from_millis(150));
    if desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("fallback focused read: {error}")))?
        .map(|window| window.id())
        != Some(window_c)
    {
        return Err(ProbeFailure::Failed(
            "focus fallback chose the wrong surviving floating window".into(),
        ));
    }
    println!("floating_focus_fallback=surviving_float:{}", window_c.0);

    let mut conversion = EngineState::new(LayoutConfig::default());
    conversion.retile(&[window_a, window_b], screen);
    if !matches!(
        conversion.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(spool_domain::WindowClass::Floating)
        }
    ) {
        return Err(ProbeFailure::Failed(
            "tree-to-floating probe did not report floating".into(),
        ));
    }
    if conversion.model().tree.all_window_ids().contains(&window_a)
        || !conversion.model().floating_layer().contains(window_a)
    {
        return Err(ProbeFailure::Failed(
            "tree-to-floating probe left the window in both layers or neither".into(),
        ));
    }
    if !matches!(
        conversion.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(spool_domain::WindowClass::Tiled)
        }
    ) || conversion.model().floating_layer().contains(window_a)
        || !conversion.model().tree.all_window_ids().contains(&window_a)
    {
        return Err(ProbeFailure::Failed(
            "floating-to-tree probe did not restore one layer ownership".into(),
        ));
    }
    println!("tree_floating_conversion=round_trip window:{}", window_a.0);

    let before = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating move read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("floating move frame was unreadable".into()))?;
    let requested_move = FloatingGeometry::move_target(before, FocusDirection::Right);
    writer
        .place(window_a, requested_move, false)
        .map_err(|error| ProbeFailure::Failed(format!("floating move write: {error}")))?;
    let observed_move = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating move readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| {
            ProbeFailure::Failed("floating move readback frame was unreadable".into())
        })?;
    let move_outcome = FloatingGeometry::outcome(before, requested_move, observed_move);
    if move_outcome != GeometryOutcome::Applied {
        return Err(ProbeFailure::Failed(format!(
            "real floating move was not applied: {move_outcome}"
        )));
    }
    println!(
        "floating_move=accepted outcome:applied frame:{:.0}x{:.0} at {:.0},{:.0}",
        observed_move.size.width,
        observed_move.size.height,
        observed_move.origin.x,
        observed_move.origin.y
    );

    let requested_resize = FloatingGeometry::resize_target(observed_move, FocusDirection::Down);
    writer
        .place(window_a, requested_resize, false)
        .map_err(|error| ProbeFailure::Failed(format!("floating resize write: {error}")))?;
    let observed_resize = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating resize readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| {
            ProbeFailure::Failed("floating resize readback frame was unreadable".into())
        })?;
    let resize_outcome =
        FloatingGeometry::outcome(observed_move, requested_resize, observed_resize);
    if resize_outcome != GeometryOutcome::Applied {
        return Err(ProbeFailure::Failed(format!(
            "real floating resize was not applied: {resize_outcome}"
        )));
    }
    println!(
        "floating_resize=accepted outcome:applied frame:{:.0}x{:.0} at {:.0},{:.0}",
        observed_resize.size.width,
        observed_resize.size.height,
        observed_resize.origin.x,
        observed_resize.origin.y
    );

    let clamped_request = Rect::new(
        observed_resize.origin.x,
        observed_resize.origin.y,
        MIN_SIZE - 100.0,
        observed_resize.size.height,
    );
    let _ = writer.place(window_a, clamped_request, false);
    let clamped_observed = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating clamp readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("floating clamp frame was unreadable".into()))?;
    let clamp_outcome =
        FloatingGeometry::outcome(observed_resize, clamped_request, clamped_observed);
    let GeometryOutcome::Clamped(_) = clamp_outcome else {
        return Err(ProbeFailure::Failed(format!(
            "real below-minimum resize did not report a clamp: {clamp_outcome}"
        )));
    };
    println!(
        "floating_resize=clamped requested:{:.0} observed:{:.0}",
        clamped_request.size.width, clamped_observed.size.width
    );

    let fixed = desktop
        .live_window(fixed_window)
        .map_err(|error| ProbeFailure::Failed(format!("fixed floating window read: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("fixed floating helper disappeared".into()))?;
    if fixed.is_resizable {
        return Err(ProbeFailure::Failed(
            "fixed helper unexpectedly accepted AXSize writes".into(),
        ));
    }
    let refused = GeometryOutcome::Refused;
    println!(
        "floating_resize=refused capability:resizable:{} outcome:{refused}",
        fixed.is_resizable
    );
    Ok(())
}

fn verify_focus_target(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    expected: WindowId,
    helper_windows: &[WindowId],
    label: &str,
) -> Result<(), ProbeFailure> {
    writer
        .activate(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} activate: {error}")))?;
    thread::sleep(Duration::from_millis(120));
    writer
        .raise(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} AXRaise: {error}")))?;
    thread::sleep(Duration::from_millis(250));
    let focused = desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("{label} focused read: {error}")))?
        .map(|window| window.id());
    if focused != Some(expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} focused window mismatch: expected #{}, got {focused:?}",
            expected.0
        )));
    }
    let frame = desktop
        .live_window(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} frame read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} frame was unreadable")))?;
    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    let order = desktop
        .window_ids_at(center)
        .map_err(|error| ProbeFailure::Failed(format!("{label} layer order: {error}")))?;
    let helper_order: Vec<_> = order
        .iter()
        .copied()
        .filter(|window_id| helper_windows.contains(window_id))
        .collect();
    if !helper_order.contains(&expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} AXRaise left #{} absent from the helper layer order: {helper_order:?}",
            expected.0,
        )));
    }
    println!(
        "focus_direction={label} window:{} ax_raise:accepted helper_layer_order:{helper_order:?}",
        expected.0,
    );
    Ok(())
}

fn present_and_verify_bubble(
    backdrop: &mut SystemFocusBackdrop,
    tree: &ContainerTree,
    node_id: NodeId,
    screen: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let placement =
        FocusBackdropPlacement::for_tree(tree, FocusOwner::Tiling(node_id), true, screen)
            .ok_or_else(|| ProbeFailure::Failed(format!("{label} produced no bubble placement")))?;
    backdrop.present(Some(spool_domain::SpaceId(1)), Some(placement));
    if !backdrop.is_visible() {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble was not visible after placement"
        )));
    }
    if backdrop.level() != NSNormalWindowLevel - 1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble level was {}, expected {}",
            backdrop.level(),
            NSNormalWindowLevel - 1
        )));
    }
    let required_behavior =
        NSWindowCollectionBehavior::Transient | NSWindowCollectionBehavior::IgnoresCycle;
    if !backdrop.collection_behavior().contains(required_behavior)
        || backdrop
            .collection_behavior()
            .contains(NSWindowCollectionBehavior::CanJoinAllSpaces)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble collection behavior was {:?}",
            backdrop.collection_behavior()
        )));
    }
    if (backdrop.corner_radius() - placement.corner_radius).abs() > 0.1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble corner radius was {}, expected {}",
            backdrop.corner_radius(),
            placement.corner_radius
        )));
    }
    if (backdrop.border_width() - 1.0).abs() > 0.01 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble border width was {}, expected 1",
            backdrop.border_width()
        )));
    }
    let actual = backdrop.frame();
    if (actual.origin.x - placement.bubble_rect.origin.x).abs() > 1.0
        || (actual.origin.y - placement.bubble_rect.origin.y).abs() > 1.0
        || (actual.size.width - placement.bubble_rect.size.width).abs() > 1.0
        || (actual.size.height - placement.bubble_rect.size.height).abs() > 1.0
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble frame mismatch: expected {:?}, got {actual:?}",
            placement.bubble_rect
        )));
    }
    println!(
        "focus_bubble={label} window:{} frame:{:.0}x{:.0} at {:.0},{:.0} level:{} radius:{:.1} border:{:.1} visible:true",
        backdrop.window_number(),
        actual.size.width,
        actual.size.height,
        actual.origin.x,
        actual.origin.y,
        backdrop.level(),
        backdrop.corner_radius(),
        backdrop.border_width()
    );
    Ok(())
}
