use super::*;

fn set_fullscreen_state(world: &mut TestWorld, window_id: WindowId, state: bool) {
    if let Some(window) = world
        .windows
        .iter_mut()
        .find(|window| window.id() == window_id)
    {
        window.is_full_screen = state;
    }
}

#[derive(Clone)]
pub(crate) struct TestWriter(pub(crate) Rc<RefCell<TestWorld>>);

impl WindowWriting for TestWriter {
    /// Records each layout write the way the production locators distinguish
    /// them: the ordinary locator events as `write:{id}` and refuses a window
    /// the fake session does not list; the animated path events as
    /// `animated-write:{id}`; the interactive paths bump `interactive_writes`
    /// and always store the frame; the off-Space locator events as
    /// `off-space-write:{id}` and answers a platform failure, never
    /// `WindowNotFound`, for a window it cannot find.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.write_intents.push((window_id, intent));
        world.write_axes.push((window_id, intent.axes()));
        match intent.kind {
            WriteKind::Place {
                transition,
                reach,
                clamping: _,
                pid: _,
                interactive,
                axes: _,
            } => {
                let animated = false;
                let _ = transition;
                if reach == Reach::OffSpace {
                    world.writes += 1;
                    world.off_space_writes.push(window_id);
                    world
                        .events
                        .borrow_mut()
                        .push(format!("off-space-write:{}", window_id.0));
                    if world.unlocatable_windows.contains(&window_id) {
                        return Err(WindowWriteError::Platform(format!(
                            "window #{0} could not be located through AXWindows or the off-Space AX token",
                            window_id.0
                        )));
                    }
                    if world.reject_writes_for == Some(window_id) {
                        return Err(WindowWriteError::Platform("synthetic refusal".into()));
                    }
                    if !world.ignore_writes {
                        let stored_frame = world.clamp_frames_to.unwrap_or(intent.frame);
                        world.frames.insert(window_id, stored_frame);
                    }
                    if world.fail_live_after_write_for == Some(window_id) {
                        world.fail_live_window_for = Some(window_id);
                    }
                    return Ok(());
                }
                if interactive {
                    world.interactive_writes += 1;
                } else {
                    world.writes += 1;
                }
                let event = if animated {
                    format!("animated-write:{}", window_id.0)
                } else {
                    format!("write:{}", window_id.0)
                };
                world.events.borrow_mut().push(event);
                if !animated && !interactive && world.unlisted_windows.contains(&window_id) {
                    return Err(WindowWriteError::WindowNotFound(window_id));
                }
                if world.reject_writes_for == Some(window_id) {
                    return Err(WindowWriteError::Platform("synthetic refusal".into()));
                }
                if (interactive && !animated) || !world.ignore_writes {
                    let stored_frame = world.clamp_frames_to.unwrap_or(intent.frame);
                    world.frames.insert(window_id, stored_frame);
                }
                if !interactive && world.fail_live_after_write_for == Some(window_id) {
                    world.fail_live_window_for = Some(window_id);
                }
                Ok(())
            }
            WriteKind::Park { interactive } | WriteKind::Unpark { interactive } => {
                let unpark = matches!(intent.kind, WriteKind::Unpark { .. });
                let label = if unpark { "unpark" } else { "park" };
                world
                    .events
                    .borrow_mut()
                    .push(format!("{label}:{}", window_id.0));
                if interactive {
                    // The old interactive-park path recorded through
                    // `place_interactive`: it counted as an interactive
                    // write attempt, never bumped the settled-write counter,
                    // and always stored the frame.
                    world.interactive_writes += 1;
                    world
                        .events
                        .borrow_mut()
                        .push(format!("write:{}", window_id.0));
                    if world.reject_writes_for == Some(window_id) {
                        return Err(WindowWriteError::Platform("synthetic refusal".into()));
                    }
                    let stored_frame = world.clamp_frames_to.unwrap_or(intent.frame);
                    world.frames.insert(window_id, stored_frame);
                    return Ok(());
                }
                world.writes += 1;
                world
                    .events
                    .borrow_mut()
                    .push(format!("write:{}", window_id.0));
                if world.unlisted_windows.contains(&window_id) {
                    if !unpark {
                        return Err(WindowWriteError::WindowNotFound(window_id));
                    }
                    // Production Unpark allows the bounded off-Space locator.
                    world.off_space_writes.push(window_id);
                    world
                        .events
                        .borrow_mut()
                        .push(format!("off-space-write:{}", window_id.0));
                    if world.unlocatable_windows.contains(&window_id) {
                        return Err(WindowWriteError::Platform(format!(
                            "window #{0} could not be located through AXWindows or the off-Space AX token",
                            window_id.0
                        )));
                    }
                }
                if world.reject_writes_for == Some(window_id) {
                    return Err(WindowWriteError::Platform("synthetic refusal".into()));
                }
                if !world.ignore_writes {
                    let stored_frame = world.clamp_frames_to.unwrap_or(intent.frame);
                    world.frames.insert(window_id, stored_frame);
                }
                if world.fail_live_after_write_for == Some(window_id) {
                    world.fail_live_window_for = Some(window_id);
                }
                Ok(())
            }
        }
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.borrow_mut().raised.push(window_id);
        Ok(())
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        if world.vanish_all_activations || world.vanish_activation_for == Some(window_id) {
            return Err(WindowWriteError::WindowNotFound(window_id));
        }
        if world.reject_activation_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic activation refusal".into(),
            ));
        }
        world.activated.push(window_id);
        // Activation moves the system focus on a real desktop, so the fake
        // models the live fact every command reads and the snapshot fact the
        // reconcile sees.
        world.focused_window = Some(window_id);
        world.focused_now = Some(window_id);
        world
            .activation_order
            .push(format!("activate:{}", window_id.0));
        world
            .events
            .borrow_mut()
            .push(format!("activate:{}", window_id.0));
        Ok(())
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.minimize_attempts.push(window_id);
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic minimize refusal".into(),
            ));
        }
        world
            .events
            .borrow_mut()
            .push(format!("minimize:{}", window_id.0));
        Ok(())
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic close refusal".into()));
        }
        world.closed.push(window_id);
        world
            .events
            .borrow_mut()
            .push(format!("close:{}", window_id.0));
        Ok(())
    }

    fn terminate_application(&self, pid: i32) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        if world.reject_terminate {
            return Err(WindowWriteError::Platform(
                "synthetic terminate refusal".into(),
            ));
        }
        world.terminated_pids.push(pid);
        Ok(())
    }

    fn create_space_on_display(&self, display_id: &DisplayId) -> CreateSpaceOutcome {
        let mut world = self.0.borrow_mut();
        world
            .space_lifecycle_requests
            .push(SpaceLifecycleRequest::Create(display_id.clone()));
        world
            .create_space_outcome
            .unwrap_or(CreateSpaceOutcome::Unsupported)
    }

    fn destroy_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        space_index: usize,
    ) -> DestroySpaceOutcome {
        let mut world = self.0.borrow_mut();
        world
            .space_lifecycle_requests
            .push(SpaceLifecycleRequest::Destroy(
                display_id.clone(),
                space_id,
                space_index,
            ));
        world
            .destroy_space_outcome
            .unwrap_or(DestroySpaceOutcome::Unsupported)
    }

    fn move_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        target_index: usize,
    ) -> MoveSpaceOutcome {
        let mut world = self.0.borrow_mut();
        world
            .space_lifecycle_requests
            .push(SpaceLifecycleRequest::Move(
                display_id.clone(),
                space_id,
                target_index,
            ));
        world
            .move_space_outcome
            .unwrap_or(MoveSpaceOutcome::Unsupported)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.fullscreen_attempts.push(window_id);
        world
            .events
            .borrow_mut()
            .push(format!("fullscreen:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            if let Some(state) = world.fullscreen_on_failed_write {
                set_fullscreen_state(&mut world, window_id, state);
            }
            return Err(WindowWriteError::Platform(
                "synthetic fullscreen refusal".into(),
            ));
        }
        set_fullscreen_state(&mut world, window_id, true);
        Ok(())
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.fullscreen_exits.push(window_id);
        world
            .events
            .borrow_mut()
            .push(format!("exit-fullscreen:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            if let Some(state) = world.fullscreen_on_failed_write {
                set_fullscreen_state(&mut world, window_id, state);
            }
            return Err(WindowWriteError::Platform(
                "synthetic fullscreen exit refusal".into(),
            ));
        }
        set_fullscreen_state(&mut world, window_id, false);
        Ok(())
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let world = self.0.borrow();
        world
            .events
            .borrow_mut()
            .push(format!("press-minimize:{}", window_id.0));
        if world.reject_presses_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic minimize button timed out".into(),
            ));
        }
        Ok(())
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let world = self.0.borrow();
        world
            .events
            .borrow_mut()
            .push(format!("press-fullscreen:{}", window_id.0));
        if world.reject_presses_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic fullscreen button timed out".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct TestBackdrop(pub(crate) Rc<RefCell<TestWorld>>);
