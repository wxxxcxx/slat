use crate::legacy::{InstantPresentation, LayoutPresentation, LogicalWindowId, Rect};

/// The geometric transition one layout write reports (`from -> to`).
/// Every real-window layout write is an instant placement; visible motion is
/// carried by stand-in flights (ADR-0047).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameTransition {
    pub from: Option<Rect>,
    pub to: Rect,
}

impl FrameTransition {
    /// The instant structural switch every production layout write reports.
    pub fn instant(from: Option<Rect>, to: Rect) -> Self {
        Self { from, to }
    }
}

/// One running layout animation an external fact interrupted (ticket 06).
///
/// It lives here rather than beside [`LayoutPresentation`] on purpose: that
/// module's structural guard (ADR-0042 decision 3) forbids it from naming any
/// animation-machinery type, so the stateless `InstantPresentation` gains only
/// the no-op default of [`InterruptibleLayoutPresentation`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionInterruption {
    pub window_id: LogicalWindowId,
    /// The frame the real window showed before this animation first covered
    /// it, preserved across re-targets.
    pub origin: Rect,
    /// The newest target the interrupted animation would have landed on.
    pub target: Rect,
    /// The real window's landing frame for this interruption. `None` when the
    /// animation only moved a resident stand-in cover: the visible target is
    /// then the cover's proxy rect, and the real window stays at its
    /// offscreen park — the two frames are separate (ADR-0044 §3, 2026-12-04
    /// Amendment).
    pub landing: Option<Rect>,
}

/// One running layout animation the pointer's follow clock takes over
/// (ticket 07).
///
/// The timeline leaves without landing: the Split Handle gesture owns the
/// [`LayoutPresentation`] plus the interrupt hand-back: a strategy that owns
/// timelines answers what the caller needs to resolve one of them before its
/// next tick — land on the newest target (ADR-0032, no rollback) or restore
/// the pre-animation frame when that write cannot be made. The default
/// answers `None`, so the stateless implementation carries no interruption
/// knowledge.
pub trait InterruptibleLayoutPresentation: LayoutPresentation {
    fn interrupt(&mut self, window_id: LogicalWindowId) -> Option<TransitionInterruption> {
        let _ = window_id;
        None
    }
}

impl InterruptibleLayoutPresentation for InstantPresentation {}
