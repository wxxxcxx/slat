//! Layout-write grace suppression for stand-in control actions.
//!
//! Control state, hit testing and capability reads live in the
//! implementation-package host; the daemon only keeps the grace writer and
//! confirmation chain (ticket 07a2b2 finishes that cleanup).

#[cfg(test)]
mod tests {
    use super::super::control_grace::{ControlGrace, PendingControlAction};
    use super::super::writers::WriterChain;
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
        let grace = WriterChain::for_grace_test(&writer, pending);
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
