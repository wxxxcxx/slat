//! Layout-write grace suppression for stand-in control actions.
//!
//! Control state, hit testing and capability reads live in the
//! implementation-package host; the daemon only keeps the grace writer and
//! confirmation chain (ticket 07a2b2 finishes that cleanup).

use super::control_grace::ControlGrace;
use crate::standin_host::BackgroundPresentationGate;
use slat_platform_api::legacy::{
    DisplayId, LogicalWindowId, Reach, SpaceId, WindowId, WindowWriteError, WindowWriting,
    WriteAxes, WriteIntent, WriteKind,
};

/// Writer wrapper that drops layout writes for windows under a control action
/// grace period. Every other window keeps its normal settled/interactive path.
pub(in crate::engine_host) struct ControlGraceWriter<W> {
    inner: W,
    pending: ControlGrace,
    interactive: bool,
    background_gate: Option<BackgroundPresentationGate>,
}

impl<W> ControlGraceWriter<W> {
    pub(in crate::engine_host) fn new(inner: W, pending: ControlGrace) -> Self {
        Self {
            inner,
            pending,
            interactive: false,
            background_gate: None,
        }
    }

    /// Background Space pre-layout: enforce the background contract (instant
    /// off-Space placement, stand-in-gated park) before grace/registry.
    pub(in crate::engine_host) fn new_background(
        inner: W,
        pending: ControlGrace,
        gate: BackgroundPresentationGate,
    ) -> Self {
        Self {
            inner,
            pending,
            interactive: false,
            background_gate: Some(gate),
        }
    }

    /// Interactive layout pass: force every placement onto the interactive
    /// path at this assembly point without a separate wrapper layer.
    pub(in crate::engine_host) fn new_interactive(inner: W, pending: ControlGrace) -> Self {
        Self {
            inner,
            pending,
            interactive: true,
            background_gate: None,
        }
    }
}

impl<W: WindowWriting> WindowWriting for ControlGraceWriter<W> {
    /// Layout writes for a window under a control action grace period are
    /// dropped silently — the action itself decides that window's next frame,
    /// so a placement racing the action would fight it. Every other intent is
    /// a passthrough: control writes (raise, activate, minimize, button
    /// presses, close) always reach the inner writer.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let intent = if let Some(gate) = &self.background_gate {
            let frame = intent.frame;
            let kind = match intent.kind {
                WriteKind::Place {
                    clamping,
                    pid,
                    axes,
                    ..
                } => WriteKind::Place {
                    reach: Reach::OffSpace,
                    clamping,
                    pid,
                    interactive: false,
                    axes,
                },
                WriteKind::Unpark { .. } => WriteKind::Place {
                    reach: Reach::OffSpace,
                    clamping: false,
                    pid: None,
                    interactive: false,
                    axes: WriteAxes::Full,
                },
                WriteKind::Park { .. } => match gate.borrow().get(&window_id).copied() {
                    Some(true) => WriteKind::Park { interactive: false },
                    Some(false) | None => {
                        return Err(WindowWriteError::Platform(format!(
                            "background window #{} has no presentable stand-in; real window left untouched",
                            window_id.0
                        )));
                    }
                },
            };
            WriteIntent { frame, kind }
        } else {
            intent
        };
        if matches!(
            intent.kind,
            WriteKind::Park { .. } | WriteKind::Unpark { .. } | WriteKind::Place { .. }
        ) && self
            .pending
            .contains(LogicalWindowId(u64::from(window_id.0)))
        {
            return Ok(());
        }
        if self.interactive {
            let intent = match intent.kind {
                WriteKind::Place {
                    reach,
                    clamping,
                    pid,
                    axes,
                    ..
                } => WriteIntent {
                    frame: intent.frame,
                    kind: WriteKind::Place {
                        reach,
                        clamping,
                        pid,
                        interactive: true,
                        axes,
                    },
                },
                WriteKind::Park { .. } => WriteIntent {
                    frame: intent.frame,
                    kind: WriteKind::Park { interactive: true },
                },
                WriteKind::Unpark { .. } => WriteIntent {
                    frame: intent.frame,
                    kind: WriteKind::Unpark { interactive: true },
                },
            };
            return self.inner.write(window_id, intent);
        }
        self.inner.write(window_id, intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        if self.background_gate.is_some() {
            return Err(WindowWriteError::Platform(format!(
                "background Space layout must not raise window #{}",
                window_id.0
            )));
        }
        self.inner.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        if self.background_gate.is_some() {
            return Err(WindowWriteError::Platform(format!(
                "background Space layout must not activate window #{}",
                window_id.0
            )));
        }
        self.inner.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_minimize_button(window_id)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.enter_fullscreen(window_id)
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.exit_fullscreen(window_id)
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_fullscreen_button(window_id)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.close(window_id)
    }

    fn terminate_application(&self, pid: i32) -> Result<(), WindowWriteError> {
        self.inner.terminate_application(pid)
    }

    fn create_space_on_display(
        &self,
        display_id: &DisplayId,
    ) -> slat_platform_api::legacy::CreateSpaceOutcome {
        self.inner.create_space_on_display(display_id)
    }

    fn destroy_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        space_index: usize,
    ) -> slat_platform_api::legacy::DestroySpaceOutcome {
        self.inner
            .destroy_space_on_display(display_id, space_id, space_index)
    }

    fn move_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        target_index: usize,
    ) -> slat_platform_api::legacy::MoveSpaceOutcome {
        self.inner
            .move_space_on_display(display_id, space_id, target_index)
    }
}
#[cfg(test)]
mod tests {
    use super::super::control_grace::{ControlGrace, PendingControlAction};
    use super::ControlGraceWriter;
    use slat_platform_api::legacy::{
        LogicalWindowId, Rect, StandInControlAction, WindowId, WindowWriteError, WindowWriting,
        WriteAxes, WriteIntent, WriteKind,
    };
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct RecordingWriter {
        places: RefCell<Vec<WindowId>>,
        animated_places: RefCell<Vec<WindowId>>,
        parks: RefCell<Vec<WindowId>>,
        closes: RefCell<Vec<WindowId>>,
    }

    impl WindowWriting for RecordingWriter {
        fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
            match intent.kind {
                WriteKind::Park { .. } | WriteKind::Unpark { .. } => {
                    self.parks.borrow_mut().push(window_id)
                }
                WriteKind::Place { .. } => self.places.borrow_mut().push(window_id),
            }
            Ok(())
        }
        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
            self.closes.borrow_mut().push(window_id);
            Ok(())
        }
    }

    #[test]
    pub(super) fn the_grace_wrapper_drops_layout_writes_for_its_window_only() {
        let writer = RecordingWriter::default();
        let pending = ControlGrace::empty();
        pending.insert(
            LogicalWindowId(1),
            PendingControlAction {
                action: StandInControlAction::Close,
                deadline: Instant::now() + Duration::from_secs(1),
                fallback: None,
            },
        );
        let grace = ControlGraceWriter::new(&writer, pending);
        let frame = Rect::new(0.0, 0.0, 10.0, 10.0);
        let place = |clamping| WriteIntent {
            frame,
            kind: WriteKind::Place {
                reach: slat_platform_api::legacy::Reach::Visible,
                clamping,
                pid: None,
                interactive: false,
                axes: WriteAxes::Full,
            },
        };
        let place_animated = WriteIntent {
            frame,
            kind: WriteKind::Place {
                reach: slat_platform_api::legacy::Reach::Visible,
                clamping: false,
                pid: None,
                interactive: false,
                axes: WriteAxes::Full,
            },
        };

        grace.write(WindowId(1), place(true)).unwrap();
        grace.write(WindowId(1), place(false)).unwrap();
        grace.write(WindowId(1), WriteIntent::park(frame)).unwrap();
        grace.write(WindowId(1), place_animated).unwrap();
        assert!(writer.places.borrow().is_empty());
        assert!(writer.animated_places.borrow().is_empty());
        assert!(writer.parks.borrow().is_empty());

        grace.write(WindowId(2), place(true)).unwrap();
        grace.write(WindowId(2), WriteIntent::park(frame)).unwrap();
        grace.write(WindowId(2), place_animated).unwrap();
        assert_eq!(writer.places.borrow().len(), 2);
        assert_eq!(writer.animated_places.borrow().len(), 0);
        assert_eq!(writer.parks.borrow().as_slice(), &[WindowId(2)]);

        // Non-layout operations still reach the real writer, so the press and
        // any activation are never swallowed by the grace period.
        grace.close(WindowId(1)).unwrap();
        assert_eq!(writer.closes.borrow().as_slice(), &[WindowId(1)]);
    }
}
