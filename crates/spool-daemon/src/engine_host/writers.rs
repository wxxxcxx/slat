use super::*;
use crate::identity::WindowIdentityRegistry;

pub(crate) trait EngineDesktop:
    WindowReading
    + DisplayAndSpaceReading
    + PointerReading
    + PointerWriting
    + SpaceSwitching
    + WindowSpaceMoving
{
}

/// The shutdown restore pass, injected by the composition root.
///
/// Production supplies a runner that groups candidates by application and
/// restores different applications concurrently; unit tests keep the
/// single-threaded `RestoreService` because their ports are `Rc` fakes. The
/// host itself only knows this seam, so the shutdown lifecycle is identical in
/// both cases.
pub(crate) trait GracefulRestoreRunner {
    /// Give the runner the identity snapshot the shutdown pass translates
    /// through. Runners that read no ports keep the default no-op.
    fn bind_identity(&mut self, _identity: WindowIdentityRegistry) {}
    fn restore(&self, managed: &[LogicalWindowId], parked: &[LogicalWindowId]) -> usize;
}

/// The Frame Animation leg of the writer stack (ADR-0046 §1).
///
/// A layout pass still decides the target and stamps the transition kind; it
/// must not write the target itself, because that would snap the window past
/// the frames the engine is about to interpolate. So an `Animated` placement
/// is dropped here with `Ok(())`: the window was accepted by the pass (it
/// reports it `Written` and records the target effect), and the engine loop's
/// [`super::frame_animator`] writes the actual frames from the report's
/// `from → to`. Every other intent passes through unchanged, so an `Instant`
/// write, a park and every control write keep their normal path.
pub(super) struct FrameAnimatingWriter<'a, W> {
    inner: &'a W,
}

impl<'a, W: WindowWriting> FrameAnimatingWriter<'a, W> {
    /// The writer stack's frame-animation leg: an `Animated` placement is not
    /// written by the pass. It hands the window to the engine's timeline
    /// instead (the pass registers it from the report right afterwards).
    /// Every other intent passes through unchanged.
    pub(super) fn new(inner: &'a W) -> Self {
        Self { inner }
    }
}

impl<W: WindowWriting> WindowWriting for FrameAnimatingWriter<'_, W> {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        if matches!(
            intent.kind,
            WriteKind::Place {
                transition: TransitionKind::Animated,
                ..
            }
        ) {
            return Ok(());
        }
        self.inner.write(window_id, intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_minimize_button(window_id)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.close(window_id)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.enter_fullscreen(window_id)
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_fullscreen_button(window_id)
    }

    /// Forwarded: the timeline scope must reach the adapter, never stop at
    /// this stack leg (Item #166).
    fn begin_frame_timeline(&self, window_id: WindowId) {
        self.inner.begin_frame_timeline(window_id);
    }

    fn end_frame_timeline(&self, window_id: WindowId) {
        self.inner.end_frame_timeline(window_id);
    }
}

pub(super) struct InteractiveWindowWriter<'a, W>(pub(super) &'a W);

impl<W: WindowWriting> WindowWriting for InteractiveWindowWriter<'_, W> {
    /// The interactive pass's assembly-point policy: every placement this
    /// pass issues goes through the adapter's interactive path, which skips
    /// clamping and never pays the off-Space fallback scan. The pass rewrites
    /// the flag once here, at the stack's assembly point — never per call site.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let intent = match intent.kind {
            WriteKind::Place {
                transition,
                reach,
                clamping,
                pid,
                axes,
                ..
            } => WriteIntent {
                frame: intent.frame,
                kind: WriteKind::Place {
                    transition,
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
        };
        self.0.write(window_id, intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.minimize(window_id)
    }

    fn begin_frame_timeline(&self, window_id: WindowId) {
        self.0.begin_frame_timeline(window_id);
    }

    fn end_frame_timeline(&self, window_id: WindowId) {
        self.0.end_frame_timeline(window_id);
    }
}

/// The drag landing's writer for windows the gesture parked offscreen (ticket 08).
///
/// A gesture-parked window's remembered frame still names its pre-drag
/// on-screen rect — ticket 07's MouseDown park is a raw write that does not
/// touch `LayoutMemory`. This wrapper rewrites every place-family write for
/// those windows into two legs: first a `park` write resizes the window at its
/// offscreen anchor, then one instant placement carries the final frame. The
/// visible process is a single placement: no native move/resize animation, and
/// no "old size at the new position" intermediate state (ADR-0040 addendum).
/// Ticket 08 keeps the two legs even though the tiled policy is now always
/// `Instant`: the offscreen resize is what releases the gesture cover without
/// a size jump.
pub(super) struct ParkedLandingWriter<'a, W> {
    pub(super) inner: &'a W,
    /// Windows the gesture parked offscreen (ticket 07 covers with a
    /// `parked_from`). An empty set makes the wrapper a pure passthrough.
    pub(super) parked: &'a BTreeSet<WindowId>,
    pub(super) visible_frame: Rect,
    pub(super) offscreen_corner: spool_domain::OffscreenCorner,
}

impl<W: WindowWriting> ParkedLandingWriter<'_, W> {
    /// The two-leg placement: resize offscreen, then one placement that brings
    /// the window back with the final frame. A refused resize leaves the
    /// window parked and reports the refusal — the placement never runs, so
    /// the cover stays up (ADR-0021) and the next reconcile converges.
    fn place_parked(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let resize_at = spool_domain::calculate_offscreen_rect(
            frame.size,
            self.visible_frame,
            self.offscreen_corner,
        );
        self.inner
            .write(window_id, spool_domain::WriteIntent::park(resize_at))?;
        // The landing is always a whole frame: a narrowed intent that reached
        // the gesture path would leave the parked window's off-screen resize
        // or its final placement half-applied.
        self.inner.write(
            window_id,
            spool_domain::WriteIntent::place(frame, false).with_axes(spool_domain::WriteAxes::Full),
        )
    }
}

impl<W: WindowWriting> WindowWriting for ParkedLandingWriter<'_, W> {
    /// A parked window's placement is rewritten into the two-leg write; every
    /// other intent is a passthrough. Park writes stay untouched: the leg that
    /// parks the window is not itself a landing.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        if matches!(intent.kind, WriteKind::Place { .. }) && self.parked.contains(&window_id) {
            return self.place_parked(window_id, intent.frame);
        }
        self.inner.write(window_id, intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }

    fn begin_frame_timeline(&self, window_id: WindowId) {
        self.inner.begin_frame_timeline(window_id);
    }

    fn end_frame_timeline(&self, window_id: WindowId) {
        self.inner.end_frame_timeline(window_id);
    }
}

impl<T> EngineDesktop for T where
    T: WindowReading
        + DisplayAndSpaceReading
        + PointerReading
        + PointerWriting
        + SpaceSwitching
        + WindowSpaceMoving
{
}

#[cfg(test)]
mod tests {
    use super::{InteractiveWindowWriter, ParkedLandingWriter};
    use spool_domain::{
        OffscreenCorner, Rect, WindowId, WindowWriteError, WindowWriting, WriteAxes, WriteIntent,
        WriteKind,
    };
    use std::cell::RefCell;

    /// Records every intent it is handed, so the wrapper's effect on the
    /// intent is the only thing under test.
    #[derive(Default)]
    struct RecordingWriter {
        intents: RefCell<Vec<WriteIntent>>,
    }

    impl WindowWriting for RecordingWriter {
        fn write(&self, _window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
            self.intents.borrow_mut().push(intent);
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
    }

    fn frame() -> Rect {
        Rect::new(10.0, 20.0, 300.0, 200.0)
    }

    #[test]
    fn the_interactive_wrapper_keeps_the_narrowed_axes() {
        let inner = RecordingWriter::default();
        let writer = InteractiveWindowWriter(&inner);

        for axes in [
            WriteAxes::PositionOnly,
            WriteAxes::SizeOnly,
            WriteAxes::Full,
        ] {
            writer
                .write(
                    WindowId(1),
                    WriteIntent::place(frame(), false).with_axes(axes),
                )
                .unwrap();
        }

        let intents = inner.intents.borrow();
        let recorded: Vec<WriteAxes> = intents.iter().map(WriteIntent::axes).collect();
        assert_eq!(
            recorded,
            vec![
                WriteAxes::PositionOnly,
                WriteAxes::SizeOnly,
                WriteAxes::Full
            ],
            "the assembly point only rewrites `interactive`, never the axes"
        );
        assert!(
            intents.iter().all(|intent| matches!(
                intent.kind,
                WriteKind::Place {
                    interactive: true,
                    ..
                }
            )),
            "the assembly point still forces the interactive path"
        );
    }

    #[test]
    fn the_parked_landing_always_writes_a_full_frame() {
        let inner = RecordingWriter::default();
        let parked: std::collections::BTreeSet<WindowId> = [WindowId(1)].into_iter().collect();
        let writer = ParkedLandingWriter {
            inner: &inner,
            parked: &parked,
            visible_frame: frame(),
            offscreen_corner: OffscreenCorner::Right,
        };

        writer
            .write(
                WindowId(1),
                WriteIntent::place(frame(), false).with_axes(WriteAxes::PositionOnly),
            )
            .unwrap();

        let intents = inner.intents.borrow();
        assert_eq!(intents.len(), 2, "the landing is still two legs");
        assert!(
            matches!(intents[0].kind, WriteKind::Park { .. }),
            "the first leg resizes the window at its off-screen anchor"
        );
        assert_eq!(
            intents[1].axes(),
            WriteAxes::Full,
            "a narrowed intent never reaches the parked landing as-is"
        );
        assert!(
            matches!(
                intents[1].kind,
                WriteKind::Place {
                    axes: WriteAxes::Full,
                    ..
                }
            ),
            "the second leg carries the full-frame protocol"
        );
        assert_eq!(intents[1].frame, frame());
    }
}
