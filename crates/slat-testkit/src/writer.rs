use crate::desktop::ScriptedDesktop;
use slat_core::{Rect, WindowId};
use slat_platform_api::{Reach, WindowWriteError, WindowWriting, WriteIntent, WriteKind};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptedWrite {
    pub window_id: WindowId,
    pub frame: Option<Rect>,
    pub kind: ScriptedWriteKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptedWriteKind {
    /// One layout write, recorded exactly as the caller issued it — frame,
    /// animation intent, locator reach, clamping, pid hint and interactive
    /// flag are all visible to tests.
    Layout(WriteIntent),
    Raise,
    Activate,
    Minimize,
    EnterFullscreen,
}

impl ScriptedWriteKind {
    /// A desired on-screen placement through the ordinary on-screen locator.
    /// Covers both an ordinary `Place` and an explicit `Unpark`, so existing
    /// assertions looking for the landing write keep their meaning while
    /// tests can still match the intent fields when needed.
    pub fn is_place(&self) -> bool {
        matches!(
            self,
            ScriptedWriteKind::Layout(intent) if matches!(
                intent.kind,
                WriteKind::Place { reach: Reach::Visible, .. } | WriteKind::Unpark { .. }
            )
        )
    }

    /// A park write: the window moved off screen without being recorded as
    /// placed.
    pub fn is_park(&self) -> bool {
        matches!(
            self,
            ScriptedWriteKind::Layout(intent) if matches!(intent.kind, WriteKind::Park { .. })
        )
    }

    /// An unpark write: a parked window returns on screen through either
    /// locator (the adapter falls back to the off-Space one).
    pub fn is_unpark(&self) -> bool {
        matches!(
            self,
            ScriptedWriteKind::Layout(intent) if matches!(intent.kind, WriteKind::Unpark { .. })
        )
    }

    /// A placement through the bounded off-Space locator.
    pub fn is_off_space_place(&self) -> bool {
        matches!(
            self,
            ScriptedWriteKind::Layout(intent) if matches!(
                intent.kind,
                WriteKind::Place { reach: Reach::OffSpace, .. }
            )
        )
    }

    /// Any layout write — a placement or a park, whatever its fields.
    pub fn is_layout_write(&self) -> bool {
        matches!(self, ScriptedWriteKind::Layout(_))
    }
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
    /// The layout write, recorded verbatim. The visible-reach locator fails
    /// the way `AXWindows` fails for a background-Space window; the off-Space
    /// locator and park writes still reach it.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        if let WriteKind::Place {
            reach: Reach::Visible,
            ..
        } = intent.kind
            && self.off_visible_space.borrow().contains(&window_id)
        {
            return Err(WindowWriteError::WindowNotFound(window_id));
        }
        self.record(
            window_id,
            Some(intent.frame),
            ScriptedWriteKind::Layout(intent),
        )
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Raise)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Activate)?;
        // Activation moves the system's focus on a real desktop, so the fake
        // does the same: the live focus read names this window from now on.
        if let Some(desktop) = &self.desktop {
            let window = desktop
                .state()
                .borrow()
                .windows
                .iter()
                .find(|live| live.id() == window_id)
                .cloned();
            desktop.state().borrow_mut().focused = window;
        }
        Ok(())
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Minimize)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::EnterFullscreen)
    }
}
