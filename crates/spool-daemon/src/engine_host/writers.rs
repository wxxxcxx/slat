use super::*;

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
    fn restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize;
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
                ..
            } => WriteIntent {
                frame: intent.frame,
                kind: WriteKind::Place {
                    transition,
                    reach,
                    clamping,
                    pid,
                    interactive: true,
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
        self.inner
            .write(window_id, spool_domain::WriteIntent::place(frame, false))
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
