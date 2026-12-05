//! The AX frame-write protocol, split from the writer so each axis shape is
//! readable on its own.

use spool_domain::{Rect, WindowWriteError, WriteAxes};

/// Writes one frame according to `axes`.
///
/// [`WriteAxes::Full`] is `size → position → size`. Never reorder it to
/// `position → size`. macOS clamps every `AXSize` write to what fits on the
/// display the window is currently on, so a size written after the move is
/// clamped against the *old* display; the window would land on the new display
/// with a truncated frame. Writing the size first, moving, and writing the
/// same size again gives the window its full size on the display it now
/// occupies. yabai, AeroSpace, Silica, Hammerspoon and Rectangle all use this
/// order for exactly this reason
/// (`.scratch/wm-research/window-management-comparison.md` §3.1).
///
/// The single-axis shapes exist because macOS drops one of two
/// `AXSize`→`AXPosition` writes issued back to back: a write that changes only
/// one axis must not pay for the other axis's system call.
pub(crate) fn run_frame_protocol(
    frame: Rect,
    axes: WriteAxes,
    mut write_size: impl FnMut(spool_domain::Size) -> Result<(), WindowWriteError>,
    mut write_position: impl FnMut(spool_domain::Point) -> Result<(), WindowWriteError>,
) -> Result<(), WindowWriteError> {
    match axes {
        WriteAxes::Full => {
            write_size(frame.size)?;
            write_position(frame.origin)?;
            write_size(frame.size)
        }
        WriteAxes::PositionOnly => write_position(frame.origin),
        WriteAxes::SizeOnly => write_size(frame.size),
    }
}

/// Test scaffolding shared by this module's axis tests and the writer's
/// full-protocol tests, so the recorded step shape has one definition.
#[cfg(test)]
pub(crate) mod test_support {
    use super::run_frame_protocol;
    use spool_domain::{Point, Rect, Size, WindowWriteError, WriteAxes};
    use std::cell::RefCell;

    /// One frame-write step, named so tests can assert the protocol order.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub(crate) enum FrameWrite {
        Position(Point),
        Size(Size),
    }

    /// Records every step the protocol issues, optionally failing the write at
    /// `fail_at` (zero-based) to lock the error semantics.
    pub(crate) fn record(
        frame: Rect,
        axes: WriteAxes,
        fail_at: Option<usize>,
    ) -> (Vec<FrameWrite>, Result<(), WindowWriteError>) {
        let writes = RefCell::new(Vec::new());
        let write = |step: FrameWrite| {
            let mut writes = writes.borrow_mut();
            let index = writes.len();
            writes.push(step);
            if fail_at == Some(index) {
                Err(WindowWriteError::AccessibilityDenied)
            } else {
                Ok(())
            }
        };
        let result = run_frame_protocol(
            frame,
            axes,
            |size| write(FrameWrite::Size(size)),
            |origin| write(FrameWrite::Position(origin)),
        );
        (writes.into_inner(), result)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{FrameWrite, record};
    use spool_domain::{Rect, WriteAxes};

    #[test]
    fn position_only_writes_only_position() {
        let frame = Rect::new(120.0, 80.0, 900.0, 600.0);
        let (writes, result) = record(frame, WriteAxes::PositionOnly, None);

        assert!(result.is_ok());
        assert_eq!(
            writes,
            vec![FrameWrite::Position(frame.origin)],
            "a position-only write issues no AXSize write at all"
        );
    }

    #[test]
    fn size_only_writes_only_size() {
        let frame = Rect::new(120.0, 80.0, 900.0, 600.0);
        let (writes, result) = record(frame, WriteAxes::SizeOnly, None);

        assert!(result.is_ok());
        assert_eq!(
            writes,
            vec![FrameWrite::Size(frame.size)],
            "a size-only write issues no AXPosition write at all"
        );
    }
}
