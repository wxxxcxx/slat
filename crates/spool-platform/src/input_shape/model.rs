use spool_domain::Rect;

/// Translate an engine-space rectangle into overlay window-local coordinates.
///
/// Engine rectangles are global with a top-left origin; the window-local shape
/// uses the same convention, so this is only the display origin translation.
/// No `y` flip happens here.
pub(crate) fn window_local_rect(rect: Rect, display_frame: Rect) -> Rect {
    Rect::new(
        rect.origin.x - display_frame.origin.x,
        rect.origin.y - display_frame.origin.y,
        rect.size.width,
        rect.size.height,
    )
}

/// The interactive handle rectangles as one window-local static union.
///
/// Every boundary is preserved exactly (no inflation); identical rectangles are
/// collapsed so the region union does not repeat work. Overlapping rectangles
/// stay overlapping: the private region API performs the union.
pub(crate) fn window_local_rects(rects: &[Rect], display_frame: Rect) -> Vec<Rect> {
    let mut local = Vec::with_capacity(rects.len());
    for rect in rects {
        let rect = window_local_rect(*rect, display_frame);
        if !local.contains(&rect) {
            local.push(rect);
        }
    }
    local
}

/// The pure state behind one window's installed shape.
///
/// A mouse down freezes the shape until the matching mouse up, so a drag that
/// leaves the handle keeps working. The freeze lives here, away from AppKit, so
/// the freeze/recompute rules are testable without a WindowServer: the AppKit
/// wrapper only installs whatever [`ShapeModel::desired`] reports.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShapeModel {
    window_frame: Rect,
    handles: Vec<Rect>,
    /// The engine-space handle set captured at mouse down. While a gesture owns
    /// the shape, the union stays this set even if placements change; the
    /// panel may still move, so the frozen set is re-expressed against the
    /// current window frame.
    frozen_handles: Option<Vec<Rect>>,
    applied: Vec<Rect>,
}

impl ShapeModel {
    pub(crate) fn new(window_frame: Rect) -> Self {
        Self {
            window_frame,
            handles: Vec::new(),
            frozen_handles: None,
            applied: Vec::new(),
        }
    }

    /// Move the origin the shape is expressed against. Called when the panel
    /// is resized or moved: the pinned screen rectangles (the frozen ones
    /// during a gesture, the current placements otherwise) are re-expressed
    /// against the new origin, so a visible handle never slides with the panel.
    pub(crate) fn set_window_frame(&mut self, window_frame: Rect) {
        self.window_frame = window_frame;
    }

    pub(crate) fn set_handles(&mut self, handles: Vec<Rect>) {
        self.handles = handles;
    }

    pub(crate) fn begin_drag(&mut self) {
        if self.frozen_handles.is_none() {
            self.frozen_handles = Some(self.handles.clone());
        }
    }

    #[cfg(test)]
    pub(crate) fn is_frozen(&self) -> bool {
        self.frozen_handles.is_some()
    }

    /// Finish a frozen gesture. Returns whether a freeze was actually active,
    /// which is the only case that needs a fresh install.
    pub(crate) fn end_drag(&mut self) -> bool {
        self.frozen_handles.take().is_some()
    }

    /// The window-local shape to install right now. A frozen gesture keeps the
    /// handle set captured at mouse down; an empty vector means the whole
    /// window passes clicks through.
    pub(crate) fn desired(&self) -> Vec<Rect> {
        let handles = self.frozen_handles.as_ref().unwrap_or(&self.handles);
        window_local_rects(handles, self.window_frame)
    }

    /// The engine-space handles the shape is frozen to, if a gesture owns it.
    #[cfg(test)]
    pub(crate) fn frozen_handles(&self) -> Option<&[Rect]> {
        self.frozen_handles.as_deref()
    }

    /// Remember what is actually installed. macOS owns hide/show across Spaces
    /// and may drop the private region, so callers reinstall even when the
    /// logical set is unchanged.
    pub(crate) fn note_applied(&mut self, rects: Vec<Rect>) {
        self.applied = rects;
    }

    pub(crate) fn applied(&self) -> &[Rect] {
        &self.applied
    }

    #[cfg(test)]
    pub(crate) fn handles(&self) -> &[Rect] {
        &self.handles
    }
}

/// Convert a window-local top-left rectangle into an AppKit layer rect.
///
/// `CALayer` frames use a bottom-left origin inside the window, so only the
/// vertical axis changes. Values stay in points; backing scale is AppKit's job.
pub(crate) fn appkit_layer_rect(local: Rect, window_height: f64) -> Rect {
    Rect::new(
        local.origin.x,
        window_height - local.origin.y - local.size.height,
        local.size.width,
        local.size.height,
    )
}
