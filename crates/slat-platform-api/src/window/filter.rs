use super::facts::Window;
use slat_core::{Point, ProcessId, Rect, Size, WindowLayer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowFilterOptions {
    pub on_screen_only: bool,
    pub standard_windows_only: bool,
    pub minimum_size: Option<SizeKey>,
    pub excludes_own_process_windows: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeKey {
    pub width: u64,
    pub height: u64,
}

impl SizeKey {
    pub const FLOOR_50: Self = Self {
        width: 50,
        height: 50,
    };

    const fn from_size(size: Size) -> Self {
        Self {
            width: size.width as u64,
            height: size.height as u64,
        }
    }

    fn allows(self, size: Size) -> bool {
        size.width >= self.width as f64 && size.height >= self.height as f64
    }
}

impl WindowFilterOptions {
    pub const fn new(
        on_screen_only: bool,
        standard_windows_only: bool,
        minimum_size: Option<SizeKey>,
        excludes_own_process_windows: bool,
    ) -> Self {
        Self {
            on_screen_only,
            standard_windows_only,
            minimum_size,
            excludes_own_process_windows,
        }
    }

    pub const fn all() -> Self {
        Self::new(false, false, None, true)
    }

    pub const fn standard_visible() -> Self {
        Self::new(true, true, Some(SizeKey::FLOOR_50), true)
    }

    /// Every standard window of every Space, excluding the caller's own
    /// process: the inventory a standalone rescue without an engine scans.
    pub const fn all_spaces_standard() -> Self {
        Self::new(false, true, Some(SizeKey::FLOOR_50), true)
    }

    pub const fn on_screen_any_window() -> Self {
        Self::new(true, false, Some(SizeKey::FLOOR_50), true)
    }

    pub const fn anywhere_any_window() -> Self {
        Self::new(false, false, Some(SizeKey::FLOOR_50), true)
    }

    /// Cheap prefilter used before any Accessibility round-trip. A missing CG
    /// size is allowed through because the capability layer may still recover
    /// it from the AX frame.
    pub fn allows_metadata(self, window: &Window, own_process: ProcessId) -> bool {
        if self.on_screen_only && !window.is_on_screen {
            return false;
        }
        if self.excludes_own_process_windows && window.pid == own_process {
            return false;
        }
        if let Some(minimum) = self.minimum_size
            && let Some(size) = window.cg_bounds.map(|rect| rect.size)
            && !minimum.allows(size)
        {
            return false;
        }
        true
    }

    /// Applies all filtering that can be decided from a named capability fact.
    ///
    /// `standard` is `None` when the subrole could not be read; the historical
    /// fallback is to accept only a normal WindowServer layer in that case.
    pub fn allows(
        self,
        window: &Window,
        own_process: ProcessId,
        standard: Option<bool>,
        accessibility_frame: Option<Rect>,
    ) -> bool {
        if self.on_screen_only && !window.is_on_screen {
            return false;
        }
        if self.excludes_own_process_windows && window.pid == own_process {
            return false;
        }
        if self.standard_windows_only {
            let is_standard = standard.unwrap_or(window.layer == WindowLayer::Normal);
            if !is_standard {
                return false;
            }
        }
        if let Some(minimum) = self.minimum_size {
            let size = filter_size(window.cg_bounds, accessibility_frame);
            if !size.is_some_and(|size| minimum.allows(size)) {
                return false;
            }
        }
        true
    }
}

pub fn filter_size(cg_bounds: Option<Rect>, accessibility_frame: Option<Rect>) -> Option<Size> {
    cg_bounds
        .map(|rect| rect.size)
        .or_else(|| accessibility_frame.map(|rect| rect.size))
}

pub fn contains_point(rect: Rect, point: Point) -> bool {
    point.x >= rect.origin.x
        && point.x < rect.origin.x + rect.size.width
        && point.y >= rect.origin.y
        && point.y < rect.origin.y + rect.size.height
}

#[allow(dead_code)]
const _: SizeKey = SizeKey::from_size(Size::new(50.0, 50.0));
