//! Read-only window facts and the capability-layer filtering rules.

use crate::{Point, ProcessId, Rect, Size, WindowId, WindowLayer};

#[derive(Debug, Clone, PartialEq)]
pub struct WindowSnapshot {
    pub alpha: f64,
    pub sharing_state: i32,
    pub raw_layer: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub id: WindowId,
    pub pid: ProcessId,
    pub app_name: Option<String>,
    pub layer: WindowLayer,
    pub is_on_screen: bool,
    pub snapshot: Option<WindowSnapshot>,
    pub cg_bounds: Option<Rect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveWindow {
    pub window: Window,
    pub frame: Option<Rect>,
    pub title: Option<String>,
    pub subrole: Option<String>,
    /// Raw `AXIdentifier` when Accessibility exposes it. Auxiliary panels such
    /// as the system Open/Save panels keep a stable identifier even when their
    /// subrole varies across presentation modes.
    pub identifier: Option<String>,
    pub has_titlebar: bool,
    pub is_movable: bool,
    pub is_resizable: bool,
    pub is_minimized: bool,
    pub is_full_screen: bool,
    pub is_hidden: bool,
}

impl LiveWindow {
    pub fn id(&self) -> WindowId {
        self.window.id
    }

    pub fn app_name(&self) -> Option<&str> {
        self.window.app_name.as_deref()
    }

    pub fn layer(&self) -> WindowLayer {
        self.window.layer
    }

    pub fn is_on_screen(&self) -> bool {
        self.window.is_on_screen
    }

    /// A normal-layer window that is currently visible enough to receive a
    /// layout write. Tiling eligibility adds the standard-window shape checks.
    pub fn is_layout_writable(&self) -> bool {
        self.window.is_on_screen && self.is_layout_writable_ignoring_on_screen()
    }

    /// Whether the window remains open and eligible to stay in an inactive
    /// Known Space's roster. WindowServer clears `is_on_screen` for windows on
    /// non-visible Spaces, so off-Space retention must not treat `is_on_screen
    /// == false` as vanished or hidden.
    pub fn is_layout_writable_ignoring_on_screen(&self) -> bool {
        self.window.layer == WindowLayer::Normal
            && !self.is_minimized
            && !self.is_full_screen
            && !self.is_hidden
    }

    /// The Window Chain's entry whitelist. Dialog-like auxiliary windows are
    /// excluded by requiring the exact standard-window subrole.
    pub fn is_standard_window(&self) -> bool {
        self.subrole.as_deref() == Some(["AX", "StandardWindow"].concat().as_str())
    }

    pub fn is_tiling_eligible(&self) -> bool {
        self.is_layout_writable()
            && self.is_resizable
            && self.has_titlebar
            && self.is_standard_window()
    }

    /// Whether this read carried any Accessibility fact for the window.
    ///
    /// A read that could identify the CoreGraphics window but not its AX
    /// element (the adapter's `facts: None`) produces a window whose
    /// AX-derived fields all sit at their defaults: no title, no subrole, not
    /// resizable, no titlebar. That is a *missing* fact, not a window
    /// reporting itself as unidentified. Callers that would otherwise change
    /// retained state from these defaults must wait for a readable read
    /// (ADR-0032 constraint 3: a failed read is not "no change").
    ///
    /// `frame` is deliberately not consulted: it has a CoreGraphics source of
    /// its own (ADR-0032's CG-bounds-first rule), so a frame alone does not
    /// prove the AX element was read.
    pub fn has_accessibility_facts(&self) -> bool {
        self.title.is_some()
            || self.subrole.is_some()
            || self.identifier.is_some()
            || self.has_titlebar
            || self.is_movable
            || self.is_resizable
            || self.is_minimized
            || self.is_full_screen
    }
}

/// Which source can answer a window's size limits on this host.
///
/// `AXMinSize` / `AXMaxSize` are absent from every macOS 27 window element the
/// AX survey probed (five applications, ten reads per attribute wherever a
/// window was reachable, none among the 28–29 attribute names). Accessibility
/// answers `kAXErrorAttributeUnsupported` (-25205), so the platform adapter
/// learns once per process that those attributes cannot answer, and the
/// WindowServer's own constraint query remains the only source.
///
/// This is a capability fact for diagnostics only. Layout decisions keep using
/// [`WindowLimits`] with its existing `*_known` semantics: an unknown minimum
/// falls back to the live frame as the projection (which can produce a
/// Snapshot Proxy), and an unknown maximum is unbounded for that pass only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowLimitsAvailability {
    /// No probe has run yet, or the probe could not conclude.
    #[default]
    Unknown,
    /// Accessibility answered at least one of `AXMinSize` / `AXMaxSize`.
    Accessibility,
    /// Neither attribute is supported; the WindowServer is the only source.
    WindowServerOnly,
}

/// Per-dimension constraint fact.
///
/// `None` is not enough to distinguish "WindowServer has not produced a
/// constraint snapshot yet" from "this application has no bound". The four
/// `*_known` flags on `WindowLimits` make that distinction explicit while
/// keeping the public numeric projection simple.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindowLimits {
    pub min_width: Option<f64>,
    pub min_height: Option<f64>,
    pub max_width: Option<f64>,
    pub max_height: Option<f64>,
    pub min_width_known: bool,
    pub min_height_known: bool,
    pub max_width_known: bool,
    pub max_height_known: bool,
}

impl WindowLimits {
    /// All dimensions are definitively unbounded.
    pub const fn unconstrained() -> Self {
        Self {
            min_width: None,
            min_height: None,
            max_width: None,
            max_height: None,
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        }
    }

    /// No constraint snapshot is available yet.
    pub const fn unknown() -> Self {
        Self {
            min_width: None,
            min_height: None,
            max_width: None,
            max_height: None,
            min_width_known: false,
            min_height_known: false,
            max_width_known: false,
            max_height_known: false,
        }
    }

    pub const fn from_sizes(min: Option<Size>, max: Option<Size>) -> Self {
        Self {
            min_width: match min {
                Some(size) => Some(size.width),
                None => None,
            },
            min_height: match min {
                Some(size) => Some(size.height),
                None => None,
            },
            max_width: match max {
                Some(size) => Some(size.width),
                None => None,
            },
            max_height: match max {
                Some(size) => Some(size.height),
                None => None,
            },
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        }
    }

    pub const fn all_known(self) -> bool {
        self.min_width_known
            && self.min_height_known
            && self.max_width_known
            && self.max_height_known
    }

    pub const fn any_unknown(self) -> bool {
        !(self.min_width_known
            && self.min_height_known
            && self.max_width_known
            && self.max_height_known)
    }

    pub const fn any_known(self) -> bool {
        self.min_width_known
            || self.min_height_known
            || self.max_width_known
            || self.max_height_known
    }

    /// Merge a newer partial snapshot without letting `unknown` overwrite a
    /// previously known value. Finite bounds win over unbounded bounds because
    /// they are the conservative value for layout convergence.
    pub fn conservative_merge(self, newer: Self) -> Self {
        let (min_width, min_width_known) = merge_minimum(
            self.min_width,
            self.min_width_known,
            newer.min_width,
            newer.min_width_known,
        );
        let (min_height, min_height_known) = merge_minimum(
            self.min_height,
            self.min_height_known,
            newer.min_height,
            newer.min_height_known,
        );
        let (max_width, max_width_known) = merge_maximum(
            self.max_width,
            self.max_width_known,
            newer.max_width,
            newer.max_width_known,
        );
        let (max_height, max_height_known) = merge_maximum(
            self.max_height,
            self.max_height_known,
            newer.max_height,
            newer.max_height_known,
        );
        Self {
            min_width,
            min_height,
            max_width,
            max_height,
            min_width_known,
            min_height_known,
            max_width_known,
            max_height_known,
        }
    }
}

fn merge_minimum(
    current: Option<f64>,
    current_known: bool,
    newer: Option<f64>,
    newer_known: bool,
) -> (Option<f64>, bool) {
    if !current_known {
        return (newer, newer_known);
    }
    if !newer_known {
        return (current, true);
    }
    match (current, newer) {
        (Some(current), Some(newer)) => (Some(current.max(newer)), true),
        (Some(current), None) => (Some(current), true),
        (None, Some(newer)) => (Some(newer), true),
        (None, None) => (None, true),
    }
}

fn merge_maximum(
    current: Option<f64>,
    current_known: bool,
    newer: Option<f64>,
    newer_known: bool,
) -> (Option<f64>, bool) {
    if !current_known {
        return (newer, newer_known);
    }
    if !newer_known {
        return (current, true);
    }
    match (current, newer) {
        (Some(current), Some(newer)) => (Some(current.min(newer)), true),
        (Some(current), None) => (Some(current), true),
        (None, Some(newer)) => (Some(newer), true),
        (None, None) => (None, true),
    }
}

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

#[cfg(test)]
mod tests {
    use super::{LiveWindow, Window, WindowFilterOptions, WindowLimits, WindowSnapshot};

    #[test]
    fn unknown_and_unbounded_limits_are_distinct_and_merge_fieldwise() {
        let unknown = WindowLimits::unknown();
        let partial = WindowLimits {
            min_width: Some(420.0),
            min_width_known: true,
            max_height: None,
            max_height_known: true,
            ..WindowLimits::unknown()
        };
        let merged = unknown.conservative_merge(partial);
        assert!(merged.min_width_known);
        assert_eq!(merged.min_width, Some(420.0));
        assert!(!merged.min_height_known);
        assert!(merged.max_height_known);
        assert_eq!(merged.max_height, None);

        let conservative = merged.conservative_merge(WindowLimits {
            min_width: Some(640.0),
            min_width_known: true,
            max_width: Some(900.0),
            max_width_known: true,
            ..WindowLimits::unknown()
        });
        assert_eq!(conservative.min_width, Some(640.0));
        assert_eq!(conservative.max_width, Some(900.0));
        assert!(!conservative.min_height_known);
    }
    use crate::{Point, ProcessId, Rect, Size, WindowId, WindowLayer};

    fn window(
        id: u32,
        pid: i32,
        layer: WindowLayer,
        on_screen: bool,
        bounds: Option<Rect>,
    ) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: Some("Synthetic".into()),
            layer,
            is_on_screen: on_screen,
            snapshot: Some(WindowSnapshot {
                alpha: 1.0,
                sharing_state: 1,
                raw_layer: layer.raw(),
            }),
            cg_bounds: bounds,
        }
    }

    #[test]
    fn presets_keep_their_historical_meaning() {
        let all = WindowFilterOptions::all();
        assert!(!all.on_screen_only);
        assert!(!all.standard_windows_only);
        assert_eq!(all.minimum_size, None);
        assert!(all.excludes_own_process_windows);

        let standard = WindowFilterOptions::standard_visible();
        assert!(standard.on_screen_only);
        assert!(standard.standard_windows_only);
        assert_eq!(standard.minimum_size, Some(super::SizeKey::FLOOR_50));

        let wide = WindowFilterOptions::on_screen_any_window();
        assert!(wide.on_screen_only);
        assert!(!wide.standard_windows_only);
        assert_eq!(wide.minimum_size, standard.minimum_size);
    }

    #[test]
    fn unknown_size_fails_the_floor_instead_of_being_excused() {
        let filter = WindowFilterOptions::on_screen_any_window();
        let candidate = window(1, 999, WindowLayer::Normal, true, None);
        assert!(!filter.allows(&candidate, ProcessId(1), None, None));
    }

    #[test]
    fn cg_bounds_win_over_the_accessibility_frame() {
        let filter = WindowFilterOptions::on_screen_any_window();
        let strip = window(
            1,
            999,
            WindowLayer::Normal,
            true,
            Some(Rect::new(0.0, 0.0, 1470.0, 32.0)),
        );
        assert!(!filter.allows(
            &strip,
            ProcessId(1),
            None,
            Some(Rect::new(0.0, 0.0, 1470.0, 923.0)),
        ));
    }

    #[test]
    fn accessibility_frame_is_only_a_fallback_for_missing_cg_bounds() {
        let filter = WindowFilterOptions::on_screen_any_window();
        let no_bounds = window(1, 999, WindowLayer::Normal, true, None);
        assert!(filter.allows(
            &no_bounds,
            ProcessId(1),
            None,
            Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
        ));
    }

    #[test]
    fn own_process_and_offscreen_windows_are_filtered_by_default() {
        let filter = WindowFilterOptions::standard_visible();
        let own = window(
            1,
            42,
            WindowLayer::Normal,
            true,
            Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
        );
        assert!(!filter.allows(&own, ProcessId(42), Some(true), None));

        let offscreen = window(
            2,
            99,
            WindowLayer::Normal,
            false,
            Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
        );
        assert!(!filter.allows(&offscreen, ProcessId(42), Some(true), None));
    }

    #[test]
    fn metadata_prefilter_rejects_cheap_failures_without_ax() {
        let filter = WindowFilterOptions::standard_visible();
        let strip = window(
            1,
            999,
            WindowLayer::Normal,
            true,
            Some(Rect::new(0.0, 0.0, 1470.0, 32.0)),
        );
        assert!(!filter.allows_metadata(&strip, ProcessId(1)));

        let unknown = window(2, 999, WindowLayer::Normal, true, None);
        assert!(filter.allows_metadata(&unknown, ProcessId(1)));
    }

    #[test]
    fn an_unreadable_subrole_falls_back_to_the_normal_layer() {
        let filter = WindowFilterOptions::standard_visible();
        let normal = window(
            1,
            99,
            WindowLayer::Normal,
            true,
            Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
        );
        let panel = window(
            2,
            99,
            WindowLayer::Floating,
            true,
            Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
        );
        assert!(filter.allows(&normal, ProcessId(42), None, None));
        assert!(!filter.allows(&panel, ProcessId(42), None, None));
    }

    #[test]
    fn layer_order_hit_testing_keeps_the_input_front_to_back_order() {
        let front = Rect::new(100.0, 100.0, 300.0, 200.0);
        let back = Rect::new(50.0, 50.0, 500.0, 400.0);
        let point = Point::new(250.0, 220.0);
        assert!(super::contains_point(front, point));
        assert!(super::contains_point(back, point));

        let windows = [
            window(11, 999, WindowLayer::Normal, true, Some(front)),
            window(12, 999, WindowLayer::Normal, true, Some(back)),
        ];
        let order: Vec<_> = windows
            .iter()
            .filter_map(|window| {
                window
                    .cg_bounds
                    .filter(|bounds| super::contains_point(*bounds, point))
                    .map(|_| window.id)
            })
            .collect();
        assert_eq!(order, [WindowId(11), WindowId(12)]);
    }

    #[test]
    fn limits_clamp_each_axis_independently() {
        let limits =
            WindowLimits::from_sizes(Some(Size::new(300.0, 200.0)), Some(Size::new(800.0, 600.0)));
        assert_eq!(limits.min_width, Some(300.0));
        assert_eq!(limits.max_height, Some(600.0));
    }

    #[test]
    fn live_window_exposes_facts_without_system_handles() {
        let live = LiveWindow {
            window: window(
                7,
                8,
                WindowLayer::Normal,
                true,
                Some(Rect::new(1.0, 2.0, 3.0, 4.0)),
            ),
            frame: Some(Rect::new(10.0, 20.0, 300.0, 400.0)),
            title: None,
            subrole: Some("standard".into()),
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        };
        assert_eq!(live.id(), WindowId(7));
        assert_eq!(live.app_name(), Some("Synthetic"));
        assert_eq!(live.layer(), WindowLayer::Normal);
    }

    #[test]
    fn inactive_space_offscreen_window_is_writable_ignoring_on_screen() {
        let mut live = LiveWindow {
            window: window(
                8,
                9,
                WindowLayer::Normal,
                false,
                Some(Rect::new(1.0, 2.0, 300.0, 400.0)),
            ),
            frame: Some(Rect::new(10.0, 20.0, 300.0, 400.0)),
            title: None,
            subrole: Some(["AX", "StandardWindow"].concat()),
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        };
        assert!(!live.is_layout_writable());
        assert!(live.is_layout_writable_ignoring_on_screen());

        live.is_minimized = true;
        assert!(!live.is_layout_writable_ignoring_on_screen());
        live.is_minimized = false;

        live.is_full_screen = true;
        assert!(!live.is_layout_writable_ignoring_on_screen());
        live.is_full_screen = false;

        live.is_hidden = true;
        assert!(!live.is_layout_writable_ignoring_on_screen());
    }
}
