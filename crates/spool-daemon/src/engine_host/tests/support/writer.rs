use super::*;

#[derive(Clone)]
pub(crate) struct TestWriter(pub(crate) Rc<RefCell<TestWorld>>);

impl WindowWriting for TestWriter {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.writes += 1;
        world
            .events
            .borrow_mut()
            .push(format!("write:{}", window_id.0));
        // `AXWindows` is scoped to the Space a display currently shows, so a
        // window on a background Space is absent from the ordinary locator.
        if world.unlisted_windows.contains(&window_id) {
            return Err(WindowWriteError::WindowNotFound(window_id));
        }
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        if !world.ignore_writes {
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
        }
        if world.fail_live_after_write_for == Some(window_id) {
            world.fail_live_window_for = Some(window_id);
        }
        Ok(())
    }

    /// The bounded off-Space locator. It is the only path that can write a
    /// window `AXWindows` does not enumerate; a window it cannot find either
    /// answers a platform failure, never `WindowNotFound` (the window may
    /// still exist).
    fn place_off_space(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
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
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
        }
        if world.fail_live_after_write_for == Some(window_id) {
            world.fail_live_window_for = Some(window_id);
        }
        Ok(())
    }

    fn place_animated(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.writes += 1;
        world
            .events
            .borrow_mut()
            .push(format!("animated-write:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        if !world.ignore_writes {
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
        }
        if world.fail_live_after_write_for == Some(window_id) {
            world.fail_live_window_for = Some(window_id);
        }
        Ok(())
    }

    fn place_animated_for_pid(
        &self,
        _pid: spool_domain::ProcessId,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        self.place_animated(window_id, frame)
    }

    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.interactive_writes += 1;
        world
            .events
            .borrow_mut()
            .push(format!("animated-write:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        if !world.ignore_writes {
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
        }
        Ok(())
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.interactive_writes += 1;
        world
            .events
            .borrow_mut()
            .push(format!("write:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        let stored_frame = world.clamp_frames_to.unwrap_or(frame);
        world.frames.insert(window_id, stored_frame);
        Ok(())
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
        world.closed.push(window_id);
        world
            .events
            .borrow_mut()
            .push(format!("close:{}", window_id.0));
        Ok(())
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.fullscreen_attempts.push(window_id);
        world
            .events
            .borrow_mut()
            .push(format!("fullscreen:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic fullscreen refusal".into(),
            ));
        }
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
