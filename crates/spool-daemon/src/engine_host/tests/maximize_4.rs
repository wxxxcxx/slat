use super::*;

#[test]
fn maximize_parks_a_new_standard_window_but_leaves_sheets_and_file_panels_visible() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let standard_id = WindowId(31);
    let sheet_id = WindowId(32);
    let panel_id = WindowId(33);
    let dialog_id = WindowId(34);
    let standard_frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let sheet_frame = Rect::new(260.0, 300.0, 420.0, 220.0);
    let panel_frame = Rect::new(300.0, 240.0, 480.0, 300.0);
    let dialog_frame = Rect::new(280.0, 220.0, 440.0, 260.0);
    for (id, frame) in [
        (standard_id, standard_frame),
        (sheet_id, sheet_frame),
        (panel_id, panel_frame),
        (dialog_id, dialog_frame),
    ] {
        let mut live = live_window(id);
        live.frame = Some(frame);
        world.borrow_mut().windows.push(live);
        world.borrow_mut().spaces.insert(id, vec![SpaceId(7)]);
        world.borrow_mut().frames.insert(id, frame);
    }
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == sheet_id)
        .unwrap()
        .subrole = Some(["AX", "Sheet"].concat());
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == panel_id)
        .unwrap()
        .identifier = Some("save-panel".into());
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == dialog_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().focused_window = Some(sheet_id);

    host.on_window_fact(WindowFactChange::Appeared(standard_id));
    host.on_window_fact(WindowFactChange::Appeared(sheet_id));
    host.on_window_fact(WindowFactChange::Appeared(panel_id));
    host.on_window_fact(WindowFactChange::Appeared(dialog_id));
    host.on_tick();

    assert!(
        host.engine
            .contains_window_in_space(SpaceId(7), standard_id),
        "a new standard window still joins the managed Space"
    );
    let standard = world.borrow().frames[&standard_id];
    assert!(
        !spool_domain::frame_is_visible(standard, &[display],),
        "a new standard window is parked offscreen: {standard:?}"
    );
    assert_eq!(
        world.borrow().frames[&sheet_id],
        sheet_frame,
        "a sheet keeps its frame"
    );
    assert_eq!(
        world.borrow().frames[&panel_id],
        panel_frame,
        "an open/save panel keeps its frame while Maximize is active"
    );
    assert_eq!(
        world.borrow().frames[&dialog_id],
        dialog_frame,
        "a dialog keeps its frame while Maximize is active"
    );
    assert_eq!(
        host.engine.maximize_target(),
        Some(WindowId(1)),
        "new windows never replace the maximized target"
    );
    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
        "a new sheet does not steal Focus Owner from the maximized window"
    );
    host.on_window_fact(WindowFactChange::Moved(sheet_id));
    host.on_tick();
    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
        "a later dirty focus check still keeps the maximized target as Focus Owner"
    );
    let parked_frame = host
        .engine
        .maximize_for_space(SpaceId(7))
        .and_then(|state| state.parked_return_frames.get(&standard_id).copied());
    assert_eq!(
        parked_frame,
        Some(standard_frame),
        "the park records the pre-maximize frame for exit"
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let layout = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let Some(node_id) = tree.find_leaf(standard_id).map(|(node_id, _)| node_id) else {
        panic!("the new standard window is in the chain");
    };
    assert_eq!(
        world.borrow().frames.get(&standard_id),
        layout.get(&node_id),
        "exit rebuilds the new window from the current chain"
    );
    assert_eq!(
        world.borrow().frames[&sheet_id],
        sheet_frame,
        "sheets are not moved back because they were never parked"
    );
    assert_eq!(
        world.borrow().frames[&dialog_id],
        dialog_frame,
        "dialogs are not moved back because they were never parked"
    );
    let panel_frame_after_exit = world.borrow().frames[&panel_id];
    assert!(
        spool_domain::frame_is_visible(panel_frame_after_exit, &[display]),
        "the file panel returns to a visible layout slot without an offscreen effect: {panel_frame_after_exit:?}"
    );
    assert!(
        !host.engine.parks_real_window(standard_id) && !host.engine.parks_real_window(panel_id),
        "exit leaves no offscreen park effect on the new windows"
    );
}

#[test]
fn maximize_does_not_park_a_new_window_that_belongs_to_an_invisible_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let hidden_space_window = WindowId(35);
    let hidden_space_frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let mut live = live_window(hidden_space_window);
    live.frame = Some(hidden_space_frame);
    world.borrow_mut().windows.push(live);
    world
        .borrow_mut()
        .spaces
        .insert(hidden_space_window, vec![SpaceId(8)]);
    world
        .borrow_mut()
        .frames
        .insert(hidden_space_window, hidden_space_frame);
    let interactive_before = world.borrow().interactive_writes;
    let settled_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(hidden_space_window));
    host.on_tick();

    assert!(
        host.engine
            .contains_window_in_space(SpaceId(8), hidden_space_window),
        "the new window joins its initialized, non-visible Known Space"
    );
    assert!(
        !host
            .engine
            .contains_window_in_space(SpaceId(7), hidden_space_window),
        "the new window is not adopted into the visible Space"
    );
    assert_eq!(
        world.borrow().frames[&hidden_space_window],
        hidden_space_frame,
        "an invisible Space's new window keeps its frame until that Space is visible"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_before,
        "Maximize does not park a window outside its visible Space"
    );
    assert_eq!(
        world.borrow().writes,
        settled_before,
        "the invisible Space defers layout instead of using the settled path"
    );
    assert_eq!(
        host.engine.maximize_target(),
        Some(WindowId(1)),
        "a hidden-Space window never replaces the maximized target"
    );
}

#[test]
fn maximize_retries_a_refused_new_window_park_without_reading_back() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let settled_writes_before = world.borrow().writes;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let new_window = WindowId(36);
    let new_frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let mut live = live_window(new_window);
    live.frame = Some(new_frame);
    world.borrow_mut().windows.push(live);
    world
        .borrow_mut()
        .spaces
        .insert(new_window, vec![SpaceId(7)]);
    world.borrow_mut().frames.insert(new_window, new_frame);
    world.borrow_mut().reject_writes_for = Some(new_window);
    let interactive_before = world.borrow().interactive_writes;

    host.on_window_fact(WindowFactChange::Appeared(new_window));
    host.on_tick();

    assert_eq!(
        world.borrow().frames[&new_window],
        new_frame,
        "a refused park write leaves the new window visible for retry"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_before + 1,
        "the first failed park uses one interactive write attempt"
    );
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the failed park does not fall back to the settled readback layout"
    );
    assert!(
        !host.engine.parks_real_window(new_window),
        "a refused write is not recorded as an applied park effect"
    );

    world.borrow_mut().reject_writes_for = None;
    host.on_window_fact(WindowFactChange::Moved(new_window));
    host.on_tick();

    let retried = world.borrow().frames[&new_window];
    assert!(
        !spool_domain::frame_is_visible(retried, &[display]),
        "the next dirty reconcile retries the same offscreen park: {retried:?}"
    );
    assert!(
        world.borrow().interactive_writes > interactive_before + 1,
        "the retry uses the interactive writer"
    );
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the retry never switches to the settled readback path"
    );
    assert!(
        host.engine.parks_real_window(new_window),
        "the accepted retry records the offscreen park effect"
    );
    assert_eq!(
        host.engine
            .maximize_for_space(SpaceId(7))
            .and_then(|state| state.parked_return_frames.get(&new_window).copied()),
        Some(new_frame),
        "retries keep the original return frame for exit"
    );
}

#[test]
fn maximize_exit_restores_a_parked_window_even_if_its_subrole_later_reads_as_a_dialog() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let window_id = WindowId(37);
    let frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let mut live = live_window(window_id);
    live.frame = Some(frame);
    world.borrow_mut().windows.push(live);
    world
        .borrow_mut()
        .spaces
        .insert(window_id, vec![SpaceId(7)]);
    world.borrow_mut().frames.insert(window_id, frame);

    host.on_window_fact(WindowFactChange::Appeared(window_id));
    host.on_tick();

    let parked = world.borrow().frames[&window_id];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the standard window is parked while Maximize is active: {parked:?}"
    );
    assert!(
        host.engine.parks_real_window(window_id),
        "the accepted park is recorded in Layout Memory"
    );

    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == window_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let restored = world.borrow().frames[&window_id];
    assert!(
        spool_domain::frame_is_visible(restored, &[display]),
        "exit pulls the already-parked window back even after its subrole changed: {restored:?}"
    );
    assert!(
        !host.engine.parks_real_window(window_id),
        "exit leaves no residual offscreen park effect"
    );
}

#[test]
fn display_change_exits_maximize_before_rebuilding_the_current_chain() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let changed = DisplayInfo {
        visible_frame: Rect::new(0.0, 25.0, 1_440.0, 875.0),
        frame: Rect::new(0.0, 0.0, 1_440.0, 900.0),
        ..single_display_with_spaces(7, 8)
    };
    world.borrow_mut().displays = vec![changed.clone()];
    host.on_system_event(SystemEvent::DisplaysChanged);
    assert_eq!(
        host.engine.maximize_target(),
        Some(WindowId(1)),
        "the state survives until its reconcile pass begins"
    );

    host.on_tick();
    assert_eq!(host.engine.maximize_target(), None);
    assert!(!host.engine.is_maximizing());
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "a display change clears the maximized surface"
    );
    assert!(
        surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::Focus),
        "the focused window returns to its focus surface"
    );
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(changed.visible_frame);
    let tree = current_view(&host.engine).spine_tree();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            assert_eq!(
                world.borrow().frames.get(&window),
                Some(&frame),
                "display change rebuilds window {window:?} from the current chain"
            );
        }
    }
    assert!(
        !world
            .borrow()
            .frames
            .values()
            .any(|frame| { frame.origin.x >= 1_000.0 || frame.origin.y >= 900.0 }),
        "no window remains at the old display's offscreen corner"
    );
}
