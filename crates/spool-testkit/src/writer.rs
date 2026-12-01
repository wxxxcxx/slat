use crate::desktop::ScriptedDesktop;
use spool_domain::{Rect, WindowId, WindowWriteError, WindowWriting};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptedWrite {
    pub window_id: WindowId,
    pub frame: Option<Rect>,
    pub kind: ScriptedWriteKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptedWriteKind {
    Place,
    Park,
    /// A placement through the bounded off-Space locator: the window belongs
    /// to a Space `AXWindows` does not list (ticket 06 landings and restores).
    OffSpacePlace,
    Raise,
    Activate,
    Minimize,
    EnterFullscreen,
}

#[derive(Clone, Default)]
pub struct ScriptedWindowWriter {
    writes: Rc<RefCell<Vec<ScriptedWrite>>>,
    reject: Rc<RefCell<Option<WindowId>>>,
    /// Windows whose on-screen lookup fails the way `AXWindows` fails for a
    /// background Space: `place` answers `WindowNotFound` while the off-Space
    /// locator still reaches them. Ticket 07's canceled-gesture restore uses
    /// this to prove the off-Space fallback, not to simulate a refused write.
    off_visible_space: Rc<RefCell<std::collections::BTreeSet<WindowId>>>,
    desktop: Option<ScriptedDesktop>,
}

impl ScriptedWindowWriter {
    pub(crate) fn attached_to(desktop: ScriptedDesktop) -> Self {
        Self {
            desktop: Some(desktop),
            ..Self::default()
        }
    }

    pub fn writes(&self) -> Rc<RefCell<Vec<ScriptedWrite>>> {
        Rc::clone(&self.writes)
    }

    pub fn reject_window(&self, window_id: WindowId) {
        *self.reject.borrow_mut() = Some(window_id);
    }

    /// Clears the scripted refusal so later writes are accepted again: the
    /// failure-path tests use it to let a following reconcile converge.
    pub fn clear_rejection(&self) {
        *self.reject.borrow_mut() = None;
    }

    /// Makes `place` answer `WindowNotFound` for `window_id` — the fact
    /// `AXWindows` reports for a window on a Space the displays do not show —
    /// while the off-Space locator still reaches it. `park` and the off-Space
    /// legs are unaffected.
    pub fn hide_from_visible_space(&self, window_id: WindowId) {
        self.off_visible_space.borrow_mut().insert(window_id);
    }

    pub fn show_in_visible_space(&self, window_id: WindowId) {
        self.off_visible_space.borrow_mut().remove(&window_id);
    }

    fn record(
        &self,
        window_id: WindowId,
        frame: Option<Rect>,
        kind: ScriptedWriteKind,
    ) -> Result<(), WindowWriteError> {
        if *self.reject.borrow() == Some(window_id) {
            return Err(WindowWriteError::Platform("scripted refusal".into()));
        }
        self.writes.borrow_mut().push(ScriptedWrite {
            window_id,
            frame,
            kind,
        });
        if let (Some(desktop), Some(frame)) = (&self.desktop, frame)
            && let Some(window) = desktop
                .state()
                .borrow_mut()
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
        {
            window.frame = Some(frame);
        }
        Ok(())
    }
}

impl WindowWriting for ScriptedWindowWriter {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        if self.off_visible_space.borrow().contains(&window_id) {
            return Err(WindowWriteError::WindowNotFound(window_id));
        }
        self.record(window_id, Some(frame), ScriptedWriteKind::Place)
    }

    fn park(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.record(window_id, Some(frame), ScriptedWriteKind::Park)
    }

    fn park_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.park(window_id, frame)
    }

    fn place_off_space(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.record(window_id, Some(frame), ScriptedWriteKind::OffSpacePlace)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Raise)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Activate)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Minimize)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::EnterFullscreen)
    }
}
